mod alter;
mod details;
mod dump;
mod map;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};

use russh::{ChannelStream, client::Msg};
use rustls::ClientConfig;
use serde_json::Value;
use tokio_postgres::{
    CancelToken, Client, Config, IsolationLevel, NoTls, SimpleQueryMessage, Transaction,
    config::{Host, SslMode},
    tls::MakeTlsConnect,
    types::ToSql,
};
use tokio_postgres_rustls::MakeRustlsConnect;

use crate::{
    Action, Cell, Change, Condition, Connection, Count, Entry, Error, Field, Filter, Image, Journal, Look,
    MAX_ROWS, Page, PageRow, Place, Result, RowChange, Ssl, State, TableInfo, Target, Test, Why,
    browse::{MAX_COUNT, MAX_RESULT, SHOWN},
    model::{expect_unchanged, text},
    rows,
    ssh::Tunnel,
    ssl,
    words::one_query,
};

const LIMIT: Duration = Duration::from_secs(10);
/// How long a working server may take to give a sign of life.
const SIGN: Duration = Duration::from_secs(5);
/// The most characters of one opened value.
const MAX_VALUE: usize = 1_000_000;

pub(crate) struct Postgres {
    client: Client,
    pub source: String,
    tls: Option<ClientConfig>,
    /// Closing it would cut the connection. With the database's address, as
    /// the SSH server sees it.
    tunnel: Option<(Arc<Tunnel>, String, u16)>,
}

/// Cancels a query from outside.
pub(crate) struct Stopper {
    token: CancelToken,
    tls: Option<ClientConfig>,
    tunnel: Option<(Arc<Tunnel>, String, u16)>,
}

impl Stopper {
    /// PostgreSQL takes this on a new connection, by the same route.
    pub async fn stop(self) -> Result<()> {
        let work = async {
            match (self.tunnel, self.tls) {
                (None, None) => self.token.cancel_query(NoTls).await?,
                (None, Some(tls)) => self.token.cancel_query(MakeRustlsConnect::new(tls)).await?,
                (Some((tunnel, host, port)), None) => {
                    self.token.cancel_query_raw(tunnel.reach(&host, port).await?, NoTls).await?;
                }
                (Some((tunnel, host, port)), Some(tls)) => {
                    let mut tls = MakeRustlsConnect::new(tls);
                    let Ok(tls) = MakeTlsConnect::<ChannelStream<Msg>>::make_tls_connect(&mut tls, &host);
                    self.token.cancel_query_raw(tunnel.reach(&host, port).await?, tls).await?;
                }
            }
            Ok(())
        };
        tokio::time::timeout(SIGN, work)
            .await
            .map_err(|_| Error::Database("the database took too long to answer".into()))?
    }
}

struct Column {
    name: String,
    /// Schema-qualified type. Has no length, so a value that is too long is
    /// refused by the database rather than silently cut.
    ty: String,
    /// Type that rounds the way the column does, for showing the result.
    shown_ty: String,
    generated: bool,
}

struct Table {
    /// Quoted and ready for SQL.
    name: String,
    oid: u32,
    columns: Vec<Column>,
    key: Vec<String>,
    /// Has rows of its own, unlike a view.
    stored: bool,
}

type Row = BTreeMap<String, Option<String>>;
type Params<'a> = Vec<&'a (dyn ToSql + Sync)>;

impl Postgres {
    pub async fn connect(to: &Connection) -> Result<Self> {
        let (mut config, must_check) = read_link(to.link.text())?;
        let checked = |ssl: &Ssl| ssl::config(&Ssl { check: ssl.check || must_check, ..ssl.clone() });
        if let Some(password) = &to.password {
            config.password(password.text());
        }
        let name = config.get_dbname().ok_or(Error::NoDatabaseName)?.to_owned();
        let port = config.get_ports().first().copied().unwrap_or(5432);
        config.application_name("Pairbase").connect_timeout(LIMIT);
        // Notices a dead network within half a minute instead of hours.
        config.keepalives_idle(LIMIT).keepalives_interval(SIGN).keepalives_retries(4);

        let (client, source, tls, tunnel) = match &to.place {
            Place::Local => {
                let host = local_host(&config)?;
                if config.get_ssl_mode() == SslMode::Require {
                    return Err(Error::BadLink("it asks for SSL, so choose Online instead".into()));
                }
                let (client, connection) = dial(config.connect(NoTls), &host, port).await?;
                tokio::spawn(connection);
                (client, format!("postgres://{host}:{port}/{name}"), None, None)
            }
            Place::Online(ssl) => {
                let host = one_host(&config)?;
                let tls = checked(ssl)?;
                config.ssl_mode(SslMode::Require);
                let (client, connection) =
                    dial(config.connect(MakeRustlsConnect::new(tls.clone())), &host, port).await?;
                tokio::spawn(connection);
                (client, format!("postgres://{host}:{port}/{name}"), Some(tls), None)
            }
            Place::Ssh { server, ssl } => {
                let host = one_host(&config)?;
                if ssl.is_none() && config.get_ssl_mode() == SslMode::Require {
                    return Err(Error::SslWanted);
                }
                let tls = ssl.as_ref().map(checked).transpose()?;
                let tunnel = Tunnel::open(server).await?;
                let stream = tunnel.reach(&host, port).await?;
                let client = if let Some(tls) = tls.clone() {
                    config.ssl_mode(SslMode::Require);
                    let mut tls = MakeRustlsConnect::new(tls);
                    let Ok(tls) = MakeTlsConnect::<ChannelStream<Msg>>::make_tls_connect(&mut tls, &host);
                    let (client, connection) = dial(config.connect_raw(stream, tls), &host, port).await?;
                    tokio::spawn(connection);
                    client
                } else {
                    config.ssl_mode(SslMode::Disable);
                    let (client, connection) = dial(config.connect_raw(stream, NoTls), &host, port).await?;
                    tokio::spawn(connection);
                    client
                };
                let source = format!("postgres://{host}:{port}/{name} {tunnel}");
                (client, source, tls, Some((Arc::new(tunnel), host, port)))
            }
        };
        // Fixed formats make the text form of a value the same every time.
        in_time(client.batch_execute(
            "SET datestyle = 'ISO, YMD'; SET intervalstyle = 'postgres'; SET timezone = 'UTC';
             SET extra_float_digits = 1; SET bytea_output = 'hex'; SET xmloption = 'content';
             SET lock_timeout = '5s'; SET statement_timeout = '60s';
             SET idle_in_transaction_session_timeout = '60s'",
        ))
        .await??;
        Ok(Self { client, source, tls, tunnel })
    }

    pub async fn answers(&self) -> bool {
        matches!(tokio::time::timeout(SIGN, self.client.check_connection()).await, Ok(Ok(())))
    }

    pub fn stopper(&self) -> Stopper {
        Stopper { token: self.client.cancel_token(), tls: self.tls.clone(), tunnel: self.tunnel.clone() }
    }

    pub fn is_closed(&self) -> bool {
        self.client.is_closed()
    }

    /// A transaction that can't write, for looking around.
    async fn looking(&mut self, seconds: u32) -> Result<Transaction<'_>> {
        let tx = self.client.build_transaction().read_only(true).start().await?;
        tx.batch_execute(&format!("SET LOCAL statement_timeout = '{seconds}s'")).await?;
        Ok(tx)
    }

    pub async fn databases(&mut self) -> Result<Vec<String>> {
        let tx = self.looking(20).await?;
        let rows = tx
            .query(
                "SELECT datname::text FROM pg_catalog.pg_database
                 WHERE datallowconn AND NOT datistemplate AND has_database_privilege(oid, 'CONNECT')
                 ORDER BY 1",
                &[],
            )
            .await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    pub async fn tables(&mut self) -> Result<Vec<TableInfo>> {
        let tx = self.looking(20).await?;
        let rows = tx
            .query(
                "SELECT n.nspname::text, c.relname::text, c.relkind IN ('v', 'm'),
                        CASE WHEN c.relkind IN ('r', 'm') AND c.reltuples >= 0 THEN c.reltuples::int8 END
                 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                 WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition
                       AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
                       AND has_schema_privilege(n.oid, 'USAGE') AND has_table_privilege(c.oid, 'SELECT')
                 ORDER BY n.nspname <> 'public', 1, 2",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| TableInfo { schema: r.get(0), name: r.get(1), view: r.get(2), about: r.get(3) })
            .collect())
    }

    pub async fn browse(&mut self, look: &Look) -> Result<Page> {
        let tx = self.looking(20).await?;
        let (table, locked) = Table::read_from(&tx, look.schema.as_deref(), &look.table).await?;
        let mut values = vec![];
        let from = table.matching(look, &mut values)?;
        let mut order = vec![];
        for sort in &look.sort {
            table.column(&sort.field)?;
            order.push(format!("t.{}{}", quote(&sort.field), if sort.down { " DESC" } else { "" }));
        }
        // Without a full order, rows could show up on two pages or on none.
        order.extend(table.key.iter().map(|k| format!("t.{}", quote(k))));
        if table.key.is_empty() && table.stored {
            order.push("t.ctid".into());
        }
        let order = if order.is_empty() { String::new() } else { format!("ORDER BY {}", order.join(", ")) };
        let shown: Vec<_> = table
            .columns
            .iter()
            .map(|c| {
                let value = format!("t.{}::text", quote(&c.name));
                if look.full { value } else { format!("left({value}, {})", SHOWN + 1) }
            })
            .collect();
        let key: Vec<_> = table.key.iter().map(|k| format!("t.{}::text", quote(k))).collect();
        let limit = look.limit();
        let sql = format!(
            "SELECT ARRAY[{}]::text[], ARRAY[{}]::text[] FROM {from} {order} LIMIT {} OFFSET {}",
            key.join(", "),
            shown.join(", "),
            limit + 1,
            look.offset
        );
        let mut found = tx.query(&sql, &values.iter().map(|v| v as _).collect::<Params>()).await?;
        let more = found.len() > limit;
        found.truncate(limit);
        let rows =
            found.iter().map(|r| PageRow { key: r.get(0), cells: cells(r.get(1), look.full) }).collect();
        Ok(Page { fields: table.fields(&tx).await?, rows, more, locked: locked.map(|e| e.to_string()) })
    }

    pub async fn count(&mut self, look: &Look) -> Result<Count> {
        let tx = self.looking(5).await?;
        let (table, _) = Table::read_from(&tx, look.schema.as_deref(), &look.table).await?;
        let mut values = vec![];
        let from = table.matching(look, &mut values)?;
        let sql = format!("SELECT count(*) FROM (SELECT FROM {from} LIMIT {}) c", MAX_COUNT + 1);
        let row = tx.query_one(&sql, &values.iter().map(|v| v as _).collect::<Params>()).await?;
        Ok(Count::new(row.get(0)))
    }

    pub async fn execute_change(&mut self, sql: &str) -> Result<u64> {
        let tx = self.client.transaction().await?;
        tx.batch_execute("SET LOCAL statement_timeout = '290s'").await?;
        let statement = tx.prepare(sql).await?;
        if !statement.columns().is_empty() {
            return Err(Error::BadChange("remove RETURNING and run a separate SELECT".into()));
        }
        let count = tx.execute(&statement, &[]).await?;
        tx.commit()
            .await
            .map_err(|e| if e.is_closed() { Error::Unclear(e.to_string()) } else { Error::from(e) })?;
        Ok(count)
    }

    pub async fn query(&mut self, sql: &str, full: bool) -> Result<Page> {
        let sql = one_query(sql)?;
        if let Some(name) = acts(sql) {
            return Err(Error::Acts(name));
        }
        let tx = self.looking(30).await?;
        // Preparing it alone first makes sure that it is one complete statement,
        // so it can't break out of the brackets below. Those only allow queries.
        let alone = tx.prepare(sql).await?;
        let fields: Vec<Field> = alone
            .columns()
            .iter()
            .map(|c| Field {
                name: c.name().into(),
                kind: c.type_().name().into(),
                key: false,
                can_be_empty: true,
                has_default: false,
                generated: false,
                text: false,
                ordered: false,
                choices: vec![],
                points_to: None,
            })
            .collect();
        if fields.is_empty() {
            return Err(Error::OnlyReads);
        }
        let limit = if full { MAX_ROWS } else { MAX_RESULT };
        let page = |mut rows: Vec<Vec<Option<String>>>, full| {
            let more = rows.len() > limit;
            rows.truncate(limit);
            let rows = rows.into_iter().map(|r| PageRow { key: vec![], cells: cells(r, full) }).collect();
            Page { fields, rows, more, locked: Some("this is the result of a query".into()) }
        };
        if stands_alone(sql) {
            // These can't go in brackets. They are short, and still can't write.
            let rows = tx.simple_query(sql).await?.into_iter().filter_map(|m| match m {
                SimpleQueryMessage::Row(r) => Some((0..r.len()).map(|i| r.get(i).map(Into::into)).collect()),
                _ => None,
            });
            return Ok(page(rows.collect(), true));
        }
        let names = names(alone.columns().len());
        let shown: Vec<_> = names
            .iter()
            .map(|n| if full { format!("q.{n}::text") } else { format!("left(q.{n}::text, {})", SHOWN + 1) })
            .collect();
        let whole = format!(
            "SELECT ARRAY[{}]::text[] FROM (\n{sql}\n) q({}) LIMIT {}",
            shown.join(", "),
            names.join(", "),
            limit + 1
        );
        let found = tx.query(&whole, &[]).await?;
        Ok(page(found.iter().map(|r| r.get(0)).collect(), full))
    }

    pub async fn query_value(&mut self, sql: &str, row: usize, column: usize) -> Result<Option<String>> {
        let sql = one_query(sql)?;
        if let Some(name) = acts(sql) {
            return Err(Error::Acts(name));
        }
        let tx = self.looking(30).await?;
        // As in `query`: one complete statement, or it could leave the brackets.
        let names = names(tx.prepare(sql).await?.columns().len());
        let name = names.get(column).ok_or_else(|| Error::NotFound("this column".into()))?;
        let whole = format!(
            "SELECT left(q.{name}::text, {MAX_VALUE}) FROM (\n{sql}\n) q({}) LIMIT 1 OFFSET {row}",
            names.join(", ")
        );
        let found = tx.query_opt(&whole, &[]).await?;
        found.map(|r| r.get(0)).ok_or_else(|| Error::NotFound("this row".into()))
    }

    pub async fn preview(&mut self, change: &Change) -> Result<Vec<RowChange>> {
        let tx = self
            .client
            .build_transaction()
            .read_only(true)
            .isolation_level(IsolationLevel::RepeatableRead)
            .start()
            .await?;
        let table = Table::load(&tx, change).await?;
        match &change.action {
            Action::Update { filter, set } => {
                table.can_set(set)?;
                let new = table.shown(&tx, set).await?;
                let rows = table.find(&tx, filter).await?;
                Ok(rows
                    .into_iter()
                    .filter_map(|before| rows::edited(table.key_of(&before), before, new.clone()))
                    .collect())
            }
            Action::Delete { filter } => Ok(table
                .find(&tx, filter)
                .await?
                .into_iter()
                .map(|row| RowChange { key: table.key_of(&row), before: Some(Image::Row(row)), after: None })
                .collect()),
            Action::Edit { rows } => {
                let keys: Vec<_> = rows.iter().map(|r| r.key.clone()).collect();
                let mut found: HashMap<Vec<String>, Row> = table
                    .find(&tx, &Filter::Keys(keys))
                    .await?
                    .into_iter()
                    .map(|row| (table.key_of(&row), row))
                    .collect();
                let mut out = vec![];
                for edit in rows {
                    table.can_set(&edit.set)?;
                    let Some(before) = found.remove(&edit.key) else {
                        return Err(Error::Conflict(vec![edit.key.clone()]));
                    };
                    let new = table.shown(&tx, &edit.set).await?;
                    out.extend(rows::edited(edit.key.clone(), before, new));
                }
                Ok(out)
            }
            Action::Insert { rows } => {
                let mut out = vec![];
                for row in rows {
                    out.push(RowChange {
                        key: vec![],
                        before: None,
                        after: Some(Image::Row(table.shown(&tx, row).await?)),
                    });
                }
                Ok(out)
            }
        }
    }

    pub async fn apply(&mut self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let tx = self.client.transaction().await?;
        let table = Table::load(&tx, &entry.change).await?;
        let counts = write_counts(&tx).await?;

        let now = table.lock(&tx, &entry.rows).await?;
        expect_unchanged(entry.rows.iter().zip(&now).map(|(r, now)| (r, r.before.as_ref(), now.as_ref())))?;

        let approved: Vec<Row> = entry.rows.iter().filter_map(|r| rows::row(&r.after).cloned()).collect();
        let written = match &entry.change.action {
            Action::Update { .. } | Action::Edit { .. } => {
                // Rows edited in different columns get their own old values in the others.
                let set = rows::asked(&entry);
                table.update(&tx, &approved, &set).await?;
                Written::Updated
            }
            Action::Delete { .. } => {
                table.delete(&tx, &entry.rows).await?;
                Written::Deleted
            }
            Action::Insert { .. } => {
                // Rows may leave out different columns, so each keeps its own defaults.
                for (change, new) in entry.rows.iter_mut().zip(&approved) {
                    change.key = table.insert(&tx, new).await?;
                }
                Written::Inserted
            }
        };
        table.only_changed(&tx, &counts, written, entry.rows.len()).await?;

        // Read back what is really there: the undo record must be the truth.
        let stored = table.lock(&tx, &entry.rows).await?;
        rows::applied::<Option<String>>(&mut entry, stored)?;
        journal.save(&entry)?;
        commit(tx, journal, &entry, None).await?;
        journal.settle(&mut entry, State::Applied)?;
        Ok(entry)
    }

    pub async fn undo(&mut self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let previous = entry.clone();
        let tx = self.client.transaction().await?;
        let table = Table::load(&tx, &entry.change).await?;
        let counts = write_counts(&tx).await?;

        let now = table.lock(&tx, &entry.rows).await?;
        expect_unchanged(entry.rows.iter().zip(&now).map(|(r, now)| (r, r.after.as_ref(), now.as_ref())))?;

        let before: Vec<Row> = entry.rows.iter().filter_map(|r| rows::row(&r.before).cloned()).collect();
        let written = match &entry.change.action {
            Action::Update { .. } | Action::Edit { .. } => {
                let changed = rows::changed::<Option<String>>(&entry);
                let changed: Vec<&str> = table
                    .columns
                    .iter()
                    .filter(|c| !c.generated && changed.contains(c.name.as_str()))
                    .map(|c| c.name.as_str())
                    .collect();
                table.update(&tx, &before, &changed).await?;
                Written::Updated
            }
            Action::Delete { .. } => {
                table.restore(&tx, &before).await?;
                Written::Inserted
            }
            Action::Insert { .. } => {
                table.delete(&tx, &entry.rows).await?;
                Written::Deleted
            }
        };
        table.only_changed(&tx, &counts, written, entry.rows.len()).await?;

        let restored = table.lock(&tx, &entry.rows).await?;
        rows::undone::<Option<String>>(&mut entry, &restored)?;
        entry.state = State::Undoing;
        journal.save(&entry)?;
        commit(tx, journal, &entry, Some(&previous)).await?;
        journal.settle(&mut entry, State::Undone)?;
        Ok(entry)
    }
}

/// Commits. If the database clearly refused, the record goes back to how it was.
async fn commit(
    tx: Transaction<'_>,
    journal: &Journal,
    entry: &Entry,
    previous: Option<&Entry>,
) -> Result<()> {
    let Err(e) = tx.commit().await else { return Ok(()) };
    if e.as_db_error().is_none() {
        return Err(Error::Unclear(e.to_string()));
    }
    match previous {
        Some(previous) => journal.save(previous)?,
        None => journal.discard(entry.id),
    }
    Err(e.into())
}

#[derive(Clone, Copy)]
enum Written {
    Inserted,
    Updated,
    Deleted,
}

type Counts = HashMap<u32, (String, [i64; 3])>;

/// Rows inserted, updated and deleted per table, as counted by this session.
async fn write_counts(tx: &Transaction<'_>) -> Result<Counts> {
    let on: String = tx.query_one("SHOW track_counts", &[]).await?.get(0);
    if on != "on" {
        return Err(Error::Unsupported(
            "this database".into(),
            "it has track_counts turned off, so side effects can't be detected".into(),
        ));
    }
    let rows = tx
        .query(
            "SELECT relid, schemaname || '.' || relname, n_tup_ins, n_tup_upd, n_tup_del
             FROM pg_catalog.pg_stat_xact_user_tables",
            &[],
        )
        .await?;
    Ok(rows.iter().map(|r| (r.get(0), (r.get(1), [r.get(2), r.get(3), r.get(4)]))).collect())
}

impl Table {
    /// A table that can be changed safely.
    async fn load(tx: &Transaction<'_>, change: &Change) -> Result<Self> {
        match Self::read_from(tx, change.schema.as_deref(), &change.table).await? {
            (table, None) => Ok(table),
            (_, Some(why)) => Err(why),
        }
    }

    /// Any table or view, and why it can't be changed, if it can't.
    async fn read_from(
        tx: &Transaction<'_>,
        schema: Option<&str>,
        table: &str,
    ) -> Result<(Self, Option<Error>)> {
        let schema = schema.unwrap_or("public");
        let label = format!("{schema}.{table}");
        let found = tx
            .query_opt(
                "SELECT c.oid, c.relkind::text, c.relrowsecurity,
                        EXISTS (SELECT FROM pg_catalog.pg_inherits i
                                WHERE i.inhparent = c.oid OR i.inhrelid = c.oid),
                        EXISTS (SELECT FROM pg_catalog.pg_rewrite r WHERE r.ev_class = c.oid)
                 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = $1 AND c.relname = $2",
                &[&schema, &table],
            )
            .await?
            .ok_or_else(|| Error::NotFound(label.clone()))?;
        let kind: String = found.get(1);
        let mut why = if kind != "r" {
            Some("it is not an ordinary table")
        } else if found.get(2) {
            Some("it uses row-level security, which can hide rows")
        } else if found.get(3) {
            Some("it is split across several tables")
        } else if found.get(4) {
            Some("it has rewrite rules")
        } else {
            None
        };
        let oid: u32 = found.get(0);
        // Lengths of text and bit types are left out of the shown type: casting
        // to them would cut the value, while storing it is an error.
        let columns: Vec<Column> = tx
            .query(
                "SELECT a.attname::text,
                        quote_ident(n.nspname) || '.' || quote_ident(t.typname),
                        CASE WHEN a.atttypmod >= 0 AND n.nspname = 'pg_catalog'
                                  AND t.typcategory NOT IN ('S', 'V', 'A')
                             THEN format_type(a.atttypid, a.atttypmod)
                             ELSE quote_ident(n.nspname) || '.' || quote_ident(t.typname) END,
                        a.attgenerated <> ''
                 FROM pg_catalog.pg_attribute a
                 JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
                 JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace
                 WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped
                 ORDER BY a.attnum",
                &[&oid],
            )
            .await?
            .iter()
            .map(|r| Column { name: r.get(0), ty: r.get(1), shown_ty: r.get(2), generated: r.get(3) })
            .collect();
        let key: Vec<String> = tx
            .query(
                "SELECT a.attname::text
                 FROM pg_catalog.pg_index i
                 CROSS JOIN LATERAL unnest(i.indkey::int2[]) WITH ORDINALITY k(attnum, n)
                 JOIN pg_catalog.pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum
                 WHERE i.indrelid = $1 AND i.indisprimary AND k.n <= i.indnkeyatts
                 ORDER BY k.n",
                &[&oid],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        if key.is_empty() {
            why = why.or(Some("it has no primary key, so its rows can't be told apart"));
        }
        let why = why.map(|why| Error::Unsupported(label, why.into()));
        let name = format!("{}.{}", quote(schema), quote(table));
        Ok((Self { name, oid, columns, key, stored: kind == "r" || kind == "m" }, why))
    }

    /// What a person needs to know about each column.
    async fn fields(&self, tx: &Transaction<'_>) -> Result<Vec<Field>> {
        let rows = tx
            .query(
                "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull,
                        a.atthasdef OR a.attidentity <> '', a.attgenerated <> '' OR a.attidentity = 'a',
                        t.typcategory = 'S',
                        t.typname NOT IN ('json', 'xml', 'point', 'line', 'lseg', 'box', 'path', 'polygon',
                                          'circle', 'xid', 'cid', 'aclitem'),
                        CASE WHEN t.oid = 'bool'::regtype THEN ARRAY['true', 'false']
                             ELSE ARRAY(SELECT e.enumlabel::text FROM pg_catalog.pg_enum e
                                        WHERE e.enumtypid = t.oid ORDER BY e.enumsortorder) END,
                        f.schema, f.name, f.field
                 FROM pg_catalog.pg_attribute a
                 JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
                 LEFT JOIN LATERAL (
                     SELECT n.nspname::text AS schema, c.relname::text AS name, r.attname::text AS field
                     FROM pg_catalog.pg_constraint k
                     JOIN pg_catalog.pg_class c ON c.oid = k.confrelid
                     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                     JOIN pg_catalog.pg_attribute r ON r.attrelid = c.oid AND r.attnum = k.confkey[1]
                     WHERE k.conrelid = a.attrelid AND k.contype = 'f' AND k.conkey = ARRAY[a.attnum]
                     ORDER BY k.oid LIMIT 1) f ON true
                 WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped
                 ORDER BY a.attnum",
                &[&self.oid],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let name: String = r.get(0);
                let target: (Option<String>, Option<String>, Option<String>) =
                    (r.get(8), r.get(9), r.get(10));
                Field {
                    key: self.key.contains(&name),
                    name,
                    kind: r.get(1),
                    can_be_empty: r.get(2),
                    has_default: r.get(3),
                    generated: r.get(4),
                    text: r.get(5),
                    ordered: r.get(6),
                    choices: r.get(7),
                    points_to: match target {
                        (Some(schema), Some(table), Some(field)) => Some(Target { schema, table, field }),
                        _ => None,
                    },
                }
            })
            .collect())
    }

    /// `table t WHERE …` for what someone is looking at.
    fn matching(&self, look: &Look, values: &mut Vec<Option<String>>) -> Result<String> {
        let mut all = vec![];
        let tests = self.tests(&look.conditions, values)?;
        if !tests.is_empty() {
            all.push(format!("({})", tests.join(if look.any { " OR " } else { " AND " })));
        }
        let search = look.search.trim();
        if !search.is_empty() && !self.columns.is_empty() {
            values.push(Some(search.to_owned()));
            let n = values.len();
            let any: Vec<_> = self.columns.iter().map(|c| has_text(&c.name, n)).collect();
            all.push(format!("({})", any.join(" OR ")));
        }
        if let Some(keys) = &look.keys {
            all.push(self.has_key(keys, values)?);
        }
        Ok(format!(
            "{} t WHERE {}",
            self.name,
            if all.is_empty() { "true".into() } else { all.join(" AND ") }
        ))
    }

    /// One test per condition, with `t` as the table.
    fn tests(&self, conditions: &[Condition], values: &mut Vec<Option<String>>) -> Result<Vec<String>> {
        let mut tests = vec![];
        for c in conditions {
            let column = self.column(&c.field)?;
            let field = format!("t.{}", quote(&c.field));
            let (op, value) = match &c.is {
                Test::Empty => {
                    tests.push(format!("{field} IS NULL"));
                    continue;
                }
                Test::NotEmpty => {
                    tests.push(format!("{field} IS NOT NULL"));
                    continue;
                }
                Test::Contains(part) => {
                    values.push(Some(part.clone()));
                    tests.push(has_text(&c.field, values.len()));
                    continue;
                }
                Test::Equal(v) => ("=", v),
                // Rows without a value also differ from it.
                Test::NotEqual(v) => ("IS DISTINCT FROM", v),
                Test::Less(v) => ("<", v),
                Test::LessOrEqual(v) => ("<=", v),
                Test::Greater(v) => (">", v),
                Test::GreaterOrEqual(v) => (">=", v),
            };
            if value.is_null() {
                return Err(Error::BadChange("use “empty” to look for missing values".into()));
            }
            values.push(text(value));
            tests.push(format!("{field} {op} ${}::text::{}", values.len(), column.ty));
        }
        Ok(tests)
    }

    /// Tests for one of these keys. Each part of a key is one array.
    fn has_key(&self, keys: &[Vec<String>], values: &mut Vec<Option<String>>) -> Result<String> {
        if self.key.is_empty() || keys.iter().any(|k| k.len() != self.key.len()) {
            return Err(Error::BadChange("a row was named without its whole key".into()));
        }
        // JSON carries all keys in a single value, whatever is in them.
        values.push(Some(serde_json::to_string(keys).map_err(std::io::Error::from)?));
        let parts: Vec<_> = self
            .key
            .iter()
            .enumerate()
            .map(|(i, k)| Ok(format!("t.{} = (k->>{i})::{}", quote(k), self.column(k)?.ty)))
            .collect::<Result<_>>()?;
        Ok(format!(
            "EXISTS (SELECT FROM jsonb_array_elements(${}::text::jsonb) k WHERE {})",
            values.len(),
            parts.join(" AND ")
        ))
    }

    fn can_set(&self, set: &BTreeMap<String, Value>) -> Result<()> {
        for name in set.keys() {
            if self.column(name)?.generated || self.key.contains(name) {
                return Err(Error::Unsupported(
                    format!("column {name}"),
                    "it is a key or is calculated by the database".into(),
                ));
            }
        }
        Ok(())
    }

    fn column(&self, name: &str) -> Result<&Column> {
        self.columns.iter().find(|c| c.name == name).ok_or_else(|| Error::NotFound(format!("column {name}")))
    }

    fn key_of(&self, row: &Row) -> Vec<String> {
        self.key.iter().filter_map(|k| row.get(k).cloned().flatten()).collect()
    }

    /// Every column of `t` as text, in one array.
    fn as_text(&self) -> String {
        let columns: Vec<_> = self.columns.iter().map(|c| format!("t.{}::text", quote(&c.name))).collect();
        format!("ARRAY[{}]::text[]", columns.join(", "))
    }

    fn read(&self, values: Vec<Option<String>>) -> Row {
        self.columns.iter().map(|c| c.name.clone()).zip(values).collect()
    }

    /// The given values the way the database will show them once stored.
    async fn shown(&self, tx: &Transaction<'_>, values: &BTreeMap<String, Value>) -> Result<Row> {
        let mut out = Row::new();
        for (name, value) in values {
            let column = self.column(name)?;
            if column.generated {
                return Err(Error::Unsupported(
                    format!("column {name}"),
                    "it is calculated by the database".into(),
                ));
            }
            let sql = format!("SELECT ($1::text::{})::text", column.shown_ty);
            out.insert(name.clone(), tx.query_one(&sql, &[&text(value)]).await?.get(0));
        }
        Ok(out)
    }

    async fn find(&self, tx: &Transaction<'_>, filter: &Filter) -> Result<Vec<Row>> {
        let mut values = vec![];
        let tests = match filter {
            Filter::Where(conditions) => self.tests(conditions, &mut values)?,
            Filter::Keys(keys) => vec![self.has_key(keys, &mut values)?],
            Filter::AllRows => vec![],
        };
        let tests = if tests.is_empty() { "true".into() } else { tests.join(" AND ") };
        let order: Vec<_> = self.key.iter().map(|k| format!("t.{}", quote(k))).collect();
        let sql = format!(
            "SELECT {} FROM {} t WHERE {tests} ORDER BY {} LIMIT {}",
            self.as_text(),
            self.name,
            order.join(", "),
            MAX_ROWS + 1
        );
        let params: Params = values.iter().map(|v| v as _).collect();
        let rows = tx.query(&sql, &params).await?;
        if rows.len() > MAX_ROWS {
            return Err(Error::TooManyRows(MAX_ROWS));
        }
        Ok(rows.iter().map(|r| self.read(r.get(0))).collect())
    }

    /// Locks the rows and returns each one's current state, in the same order.
    async fn lock(&self, tx: &Transaction<'_>, rows: &[RowChange]) -> Result<Vec<Option<Image>>> {
        let keys = self.key_arrays(rows);
        let sql = format!(
            "SELECT {} FROM {} t JOIN {} ON {} FOR UPDATE OF t",
            self.as_text(),
            self.name,
            self.unnest(&self.key, 1),
            self.matches_key()
        );
        let found = tx.query(&sql, &keys.iter().map(|k| k as _).collect::<Params>()).await?;
        let mut found: HashMap<Vec<String>, Row> =
            found.iter().map(|r| self.read(r.get(0))).map(|row| (self.key_of(&row), row)).collect();
        Ok(rows.iter().map(|r| found.remove(&r.key).map(Image::Row)).collect())
    }

    async fn update(&self, tx: &Transaction<'_>, rows: &[Row], columns: &[&str]) -> Result<()> {
        let mut names = self.key.clone();
        names.extend(columns.iter().map(|c| c.to_string()));
        let set: Vec<_> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| Ok(format!("{} = v.c{}::{}", quote(c), self.key.len() + i, self.column(c)?.ty)))
            .collect::<Result<_>>()?;
        let sql = format!(
            "UPDATE {} t SET {} FROM {} WHERE {}",
            self.name,
            set.join(", "),
            self.unnest(&names, 1),
            self.matches_key()
        );
        let values = arrays(rows, &names);
        tx.execute(&sql, &values.iter().map(|v| v as _).collect::<Params>()).await?;
        Ok(())
    }

    async fn delete(&self, tx: &Transaction<'_>, rows: &[RowChange]) -> Result<()> {
        let sql = format!(
            "DELETE FROM {} t USING {} WHERE {}",
            self.name,
            self.unnest(&self.key, 1),
            self.matches_key()
        );
        let keys = self.key_arrays(rows);
        tx.execute(&sql, &keys.iter().map(|k| k as _).collect::<Params>()).await?;
        Ok(())
    }

    /// Adds one new row and returns its key. Columns left out get their defaults.
    async fn insert(&self, tx: &Transaction<'_>, row: &Row) -> Result<Vec<String>> {
        let mut names = vec![];
        let mut values = vec![];
        for (i, name) in row.keys().enumerate() {
            names.push(quote(name));
            values.push(format!("${}::text::{}", i + 1, self.column(name)?.ty));
        }
        let what = if names.is_empty() {
            "DEFAULT VALUES".into()
        } else {
            format!("({}) VALUES ({})", names.join(", "), values.join(", "))
        };
        let key: Vec<_> = self.key.iter().map(|k| format!("{}::text", quote(k))).collect();
        let sql = format!("INSERT INTO {} {what} RETURNING ARRAY[{}]::text[]", self.name, key.join(", "));
        let params: Params = row.values().map(|v| v as _).collect();
        // A trigger may skip the row, in which case nothing comes back.
        let added = tx.query_opt(&sql, &params).await?.ok_or(Error::ResultDiffers)?;
        Ok(added.get(0))
    }

    /// Puts deleted rows back with every value they had, including the key.
    async fn restore(&self, tx: &Transaction<'_>, rows: &[Row]) -> Result<()> {
        let columns: Vec<&Column> = self.columns.iter().filter(|c| !c.generated).collect();
        let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        let list: Vec<_> = names.iter().map(|n| quote(n)).collect();
        let values: Vec<_> = columns.iter().enumerate().map(|(i, c)| format!("v.c{i}::{}", c.ty)).collect();
        let sql = format!(
            "INSERT INTO {} ({}) OVERRIDING SYSTEM VALUE SELECT {} FROM {}",
            self.name,
            list.join(", "),
            values.join(", "),
            self.unnest(&names, 1)
        );
        let arrays = arrays(rows, &names);
        tx.execute(&sql, &arrays.iter().map(|v| v as _).collect::<Params>()).await?;
        Ok(())
    }

    /// Refuses if anything other than the expected rows of this table was
    /// written, for example by a trigger or a cascading delete.
    async fn only_changed(
        &self,
        tx: &Transaction<'_>,
        before: &Counts,
        written: Written,
        rows: usize,
    ) -> Result<()> {
        // Run deferred checks and triggers now, so that they are counted too.
        tx.batch_execute("SET CONSTRAINTS ALL IMMEDIATE").await?;
        let mut others = BTreeSet::new();
        for (oid, (name, counts)) in write_counts(tx).await? {
            let old = before.get(&oid).map_or([0; 3], |c| c.1);
            let delta: [i64; 3] = std::array::from_fn(|i| counts[i] - old[i]);
            let expected = match written {
                _ if oid != self.oid => [0; 3],
                Written::Inserted => [rows as i64, 0, 0],
                Written::Updated => [0, rows as i64, 0],
                Written::Deleted => [0, 0, rows as i64],
            };
            if delta != expected {
                others.insert(if oid == self.oid { format!("other rows of {name}") } else { name });
            }
        }
        if others.is_empty() {
            Ok(())
        } else {
            Err(Error::SideEffects(others.into_iter().collect::<Vec<_>>().join(", ")))
        }
    }

    /// `unnest($1::text[], …) v(c0, …)`: many rows in one round trip.
    fn unnest(&self, names: &[String], first: usize) -> String {
        let params: Vec<_> = (0..names.len()).map(|i| format!("${}::text[]", first + i)).collect();
        let columns: Vec<_> = (0..names.len()).map(|i| format!("c{i}")).collect();
        format!("unnest({}) v({})", params.join(", "), columns.join(", "))
    }

    fn matches_key(&self) -> String {
        let parts: Vec<_> = self
            .key
            .iter()
            .enumerate()
            .filter_map(|(i, k)| {
                let column = self.columns.iter().find(|c| &c.name == k)?;
                Some(format!("t.{} = v.c{i}::{}", quote(k), column.ty))
            })
            .collect();
        parts.join(" AND ")
    }

    fn key_arrays(&self, rows: &[RowChange]) -> Vec<Vec<Option<String>>> {
        (0..self.key.len()).map(|i| rows.iter().map(|r| r.key.get(i).cloned()).collect()).collect()
    }
}

/// One array per column.
fn arrays(rows: &[Row], names: &[String]) -> Vec<Vec<Option<String>>> {
    names.iter().map(|n| rows.iter().map(|r| r.get(n).cloned().flatten()).collect()).collect()
}

fn cells(values: Vec<Option<String>>, full: bool) -> Vec<Cell> {
    values.into_iter().map(|v| Cell::new(v, false, full)).collect()
}

fn names(columns: usize) -> Vec<String> {
    (0..columns).map(|i| format!("c{i}")).collect()
}

/// `EXPLAIN` and `SHOW` give rows but can't be part of another query.
fn stands_alone(sql: &str) -> bool {
    let mut rest = sql.trim_start();
    loop {
        let after = if rest.starts_with("--") {
            rest.split_once('\n').map(|(_, after)| after)
        } else if rest.starts_with("/*") {
            rest.split_once("*/").map(|(_, after)| after)
        } else {
            break;
        };
        let Some(after) = after else { return false };
        rest = after.trim_start();
    }
    let word: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
    word.eq_ignore_ascii_case("explain") || word.eq_ignore_ascii_case("show")
}

/// Functions that do something even in a read-only transaction, by the start of
/// their name. This is against accidents: a function of the person's own could
/// still call one.
const ACTS: [&str; 24] = [
    "dblink",
    "lo_export",
    "lo_import",
    "pg_advisory_",
    "pg_backup_",
    "pg_cancel_backend",
    "pg_copy_",
    "pg_create_",
    "pg_drop_",
    "pg_file_",
    "pg_import_system_collations",
    "pg_log_",
    "pg_logical_",
    "pg_promote",
    "pg_reload_conf",
    "pg_replication_",
    "pg_rotate_logfile",
    "pg_start_backup",
    "pg_stat_reset",
    "pg_stat_statements_reset",
    "pg_stop_backup",
    "pg_switch_wal",
    "pg_terminate_backend",
    "pg_try_advisory_",
];

/// The first function in this query that would do more than read.
fn acts(sql: &str) -> Option<String> {
    let mut rest = sql;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic() || c == '_') {
        rest = &rest[start..];
        let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).unwrap_or(rest.len());
        let word = rest[..end].to_ascii_lowercase();
        rest = &rest[end..];
        let called = rest.trim_start_matches('"').trim_start().starts_with('(');
        if called
            && (ACTS.iter().any(|a| word.starts_with(a))
                || word == "pg_wal_replay_pause"
                || word == "pg_wal_replay_resume")
        {
            return Some(word);
        }
    }
    None
}

/// Reads a link as other tools write it, and whether it insists on checking
/// the certificate. Settings that only matter to another tool are left out.
fn read_link(link: &str) -> Result<(Config, bool)> {
    // A password may hold a `?` too, so look behind it, as the driver does.
    let from = link.find('@').unwrap_or(0);
    let (start, options) = link[from..]
        .split_once('?')
        .map_or((link, ""), |(before, options)| (&link[..from + before.len()], options));
    let mut must_check = false;
    let mut kept = vec![];
    for option in options.split('&') {
        let (name, value) = option.split_once('=').unwrap_or((option, ""));
        match (name, value) {
            ("sslmode", "verify-ca" | "verify-full") => {
                must_check = true;
                kept.push("sslmode=require");
            }
            ("sslmode", "no-verify") | ("ssl", "true" | "1") => kept.push("sslmode=require"),
            ("sslmode", "allow") => kept.push("sslmode=prefer"),
            ("sslrootcert", "system") => {}
            ("sslcert" | "sslkey" | "sslrootcert" | "sslcrl", _) => {
                return Err(Error::BadLink(
                    "choose certificate files under SSL in the advanced options, not in the link".into(),
                ));
            }
            (
                "user"
                | "password"
                | "dbname"
                | "options"
                | "application_name"
                | "sslmode"
                | "sslnegotiation"
                | "host"
                | "hostaddr"
                | "port"
                | "connect_timeout"
                | "tcp_user_timeout"
                | "keepalives"
                | "keepalives_idle"
                | "keepalives_interval"
                | "keepalives_retries"
                | "target_session_attrs"
                | "channel_binding"
                | "load_balance_hosts"
                | "require_auth",
                _,
            ) => kept.push(option),
            _ => {}
        }
    }
    let link = if kept.is_empty() { start.to_owned() } else { format!("{start}?{}", kept.join("&")) };
    let config = link.parse().map_err(|e: tokio_postgres::Error| {
        Error::BadLink(std::error::Error::source(&e).map_or_else(|| e.to_string(), ToString::to_string))
    })?;
    Ok((config, must_check))
}

/// Compares plain text, so `%` and `_` have no special meaning.
fn has_text(column: &str, value: usize) -> String {
    format!("strpos(lower(t.{}::text), lower(${value}::text)) > 0", quote(column))
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(crate) fn is_local(host: &str) -> bool {
    host == "localhost"
        || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Checks that every address in the link is on this computer.
fn local_host(config: &Config) -> Result<String> {
    for host in config.get_hosts() {
        match host {
            Host::Tcp(h) if !is_local(h) => return Err(Error::NotLocal(h.clone())),
            _ => {}
        }
    }
    // `hostaddr` would win over the host that was just checked.
    if let Some(ip) = config.get_hostaddrs().iter().find(|ip| !ip.is_loopback()) {
        return Err(Error::NotLocal(ip.to_string()));
    }
    Ok(match config.get_hosts().first() {
        Some(Host::Tcp(h)) => h.clone(),
        _ => "localhost".into(),
    })
}

/// Undo has to find the same database again, so the link must name exactly one.
fn one_host(config: &Config) -> Result<String> {
    if !config.get_hostaddrs().is_empty() {
        return Err(Error::BadLink("put the address in place of the host name, not in hostaddr".into()));
    }
    match config.get_hosts() {
        [Host::Tcp(host)] => Ok(host.clone()),
        _ => Err(Error::BadLink("it must name exactly one server".into())),
    }
}

async fn in_time<T>(work: impl Future<Output = T>) -> Result<T> {
    tokio::time::timeout(LIMIT * 2, work)
        .await
        .map_err(|_| Error::Database("the database took too long to answer".into()))
}

/// Connects, and says what is wrong if that fails.
async fn dial<T>(
    work: impl Future<Output = Result<T, tokio_postgres::Error>>,
    host: &str,
    port: u16,
) -> Result<T> {
    // The driver's own limit covers only part of the connection.
    match tokio::time::timeout(LIMIT * 2, work).await {
        Ok(done) => done.map_err(|e| explain(e, host, port)),
        Err(_) => Err(Error::Unreachable(format!("{host}:{port}"), Why::Slow)),
    }
}

/// While connecting, the driver keeps the useful part of an error one level down.
fn explain(e: tokio_postgres::Error, host: &str, port: u16) -> Error {
    let unreachable = |why| Error::Unreachable(format!("{host}:{port}"), why);
    if e.as_db_error().is_some() {
        return e.into();
    }
    if e.is_closed() {
        return unreachable(Why::HungUp);
    }
    let Some(cause) = std::error::Error::source(&e) else {
        // It has no name for this, only this text.
        return if e.to_string() == "unexpected message from server" {
            unreachable(Why::Strange)
        } else {
            e.into()
        };
    };
    if let Some(cause) = cause.downcast_ref::<std::io::Error>() {
        return match cause.get_ref().and_then(|c| c.downcast_ref::<rustls::Error>()) {
            Some(rustls::Error::InvalidCertificate(why)) => Error::NotTrusted(host.into(), why.to_string()),
            Some(why) => Error::SslRefused(host.into(), why.to_string()),
            None => unreachable(cause.into()),
        };
    }
    match cause.to_string().as_str() {
        "password missing" => Error::SignInRefused("it wants a password, and none was given".into()),
        "server does not support TLS" => Error::NoSsl(host.into()),
        why => Error::Database(format!("{e}: {why}")),
    }
}

/// The one server a link names, for testing SSL on its own.
pub(crate) fn server(to: &Connection) -> Result<(String, u16)> {
    let (config, _) = read_link(to.link.text())?;
    Ok((one_host(&config)?, config.get_ports().first().copied().unwrap_or(5432)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_links_from_other_tools() {
        let mode = |options: &str| {
            let (config, must_check) =
                read_link(&format!("postgres://u:p?x@db.example/shop{options}")).unwrap();
            assert_eq!((config.get_dbname(), config.get_password()), (Some("shop"), Some(&b"p?x"[..])));
            (config.get_ssl_mode(), must_check)
        };
        assert_eq!(mode(""), (SslMode::Prefer, false));
        assert_eq!(mode("?sslmode=verify-full&sslrootcert=system"), (SslMode::Require, true));
        assert_eq!(mode("?pgbouncer=true&sslmode=no-verify&schema=public"), (SslMode::Require, false));
        assert_eq!(mode("?connection_limit=5&pool_timeout=0"), (SslMode::Prefer, false));
        for bad in ["sslrootcert=/a.pem", "require_auth=scram-sha-256", "sslmode=nonsense"] {
            assert!(read_link(&format!("postgres://db/shop?{bad}")).is_err(), "{bad}");
        }
        assert!(read_link("postgres://db/shop?options=a%40b").unwrap().0.get_options().is_some());
    }

    #[test]
    fn knows_what_stands_alone() {
        for sql in ["explain select 1", " -- hi\n/* a */ EXPLAIN (analyze) select 1", "show all"] {
            assert!(stands_alone(sql), "{sql}");
        }
        for sql in ["select 1", "showcase", "-- explain", "/* explain"] {
            assert!(!stands_alone(sql), "{sql}");
        }
    }
}
