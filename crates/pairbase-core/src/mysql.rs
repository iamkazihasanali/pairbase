//! MySQL and MariaDB.

mod alter;
mod details;
mod dump;
mod map;

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};

use mysql_async::{
    ClientIdentity, Column as Heading, Conn, Opts, OptsBuilder, Params, Row as Found, SslOpts, Value as Raw,
    consts::ColumnType, prelude::Queryable,
};
use serde_json::Value;

use crate::{
    Action, Cell, Change, Condition, Connection, Count, Entry, Error, Field, Filter, Image, Journal, Look,
    MAX_ROWS, Page, PageRow, Place, Result, RowChange, Ssl, State, TableInfo, Target, Test, Why,
    browse::{MAX_COUNT, MAX_RESULT, SHOWN},
    connection::{decode, expand},
    model::{expect_unchanged, hex, text, unhex},
    postgres::is_local,
    rows,
    ssh::Tunnel,
    ssl,
    words::{one_query, words},
};

const LIMIT: Duration = Duration::from_secs(10);
/// How long a working server may take to give a sign of life.
const SIGN: Duration = Duration::from_secs(5);
/// The most characters of one opened value.
const MAX_VALUE: usize = 1_000_000;
/// The most values in one statement. The protocol allows 65,535.
const MAX_PARAMS: usize = 20_000;
/// Rows written by one statement, if each gets its own values.
const BATCH: usize = 100;

/// `NO_AUTO_VALUE_ON_ZERO` keeps a 0 a 0, and strict mode refuses a value that
/// doesn't fit instead of cutting it. Old dates like 0000-00-00 stay possible.
const MODE: &str =
    "STRICT_ALL_TABLES,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION,NO_AUTO_VALUE_ON_ZERO";

type Row = BTreeMap<String, Option<String>>;

pub(crate) struct Mysql {
    /// Taken out while it is in use. If a call is dropped halfway, the driver
    /// may be in the middle of an answer, so the connection isn't used again.
    conn: Option<Conn>,
    pub source: String,
    maria: bool,
    route: Route,
    id: u32,
}

/// How to reach the server.
#[derive(Clone)]
struct Route {
    opts: Opts,
    /// Closing it would cut the connection. With the database's address, as
    /// the SSH server sees it.
    tunnel: Option<(Arc<Tunnel>, String, u16)>,
}

impl Route {
    async fn connect(&self) -> Result<Conn> {
        let mut opts = self.opts.clone();
        if let Some((tunnel, host, port)) = &self.tunnel {
            let local = tunnel.one_guest(host, *port).await?;
            opts = OptsBuilder::from_opts(opts).ip_or_hostname("127.0.0.1").tcp_port(local).into();
        }
        match tokio::time::timeout(LIMIT, Conn::new(opts)).await {
            Ok(done) => done.map_err(|e| self.explain(e)),
            Err(_) => Err(self.unreachable(Why::Slow)),
        }
    }

    /// The server as the person knows it, not our end of the tunnel.
    fn place(&self) -> (&str, u16) {
        match &self.tunnel {
            Some((_, host, port)) => (host.as_str(), *port),
            None => (self.opts.ip_or_hostname(), self.opts.tcp_port()),
        }
    }

    fn unreachable(&self, why: Why) -> Error {
        let (host, port) = self.place();
        Error::Unreachable(format!("{host}:{port}"), why)
    }

    fn explain(&self, e: mysql_async::Error) -> Error {
        use mysql_async::{DriverError, IoError};
        let (host, _) = self.place();
        match e {
            mysql_async::Error::Driver(DriverError::ConnectionClosed) => self.unreachable(Why::HungUp),
            mysql_async::Error::Driver(
                DriverError::UnexpectedPacket { .. }
                | DriverError::PacketOutOfOrder
                | DriverError::PacketTooLarge
                | DriverError::CantParseServerVersion { .. },
            ) => self.unreachable(Why::Strange),
            mysql_async::Error::Driver(DriverError::NoClientSslFlagFromServer) => Error::NoSsl(host.into()),
            mysql_async::Error::Io(IoError::Io(e)) => {
                match e.get_ref().and_then(|c| c.downcast_ref::<rustls::Error>()) {
                    Some(rustls::Error::InvalidCertificate(why)) => {
                        Error::NotTrusted(host.into(), why.to_string())
                    }
                    Some(why) => Error::SslRefused(host.into(), why.to_string()),
                    None => self.unreachable((&e).into()),
                }
            }
            e => e.into(),
        }
    }
}

/// Stops a query from outside.
pub(crate) struct Stopper {
    route: Route,
    id: u32,
}

impl Stopper {
    /// The server takes this on a new connection, by the same route.
    pub async fn stop(self) -> Result<()> {
        let work = async {
            let mut conn = self.route.connect().await?;
            conn.query_drop(format!("KILL QUERY {}", self.id)).await?;
            let _ = conn.disconnect().await;
            Ok(())
        };
        in_time(work).await?
    }
}

async fn in_time<T>(work: impl Future<Output = T>) -> Result<T> {
    tokio::time::timeout(LIMIT, work)
        .await
        .map_err(|_| Error::Database("the database took too long to answer".into()))
}

impl From<mysql_async::Error> for Error {
    fn from(e: mysql_async::Error) -> Self {
        let e = match e {
            mysql_async::Error::Server(e) => e,
            // MySQL also asks for one of these at random if there is no such user.
            mysql_async::Error::Driver(mysql_async::DriverError::UnknownAuthPlugin { name }) => {
                return Self::SignInRefused(format!(
                    "access denied: this user doesn't exist, or signs in with {name}, which Pairbase doesn't know"
                ));
            }
            e => return Self::Database(e.to_string()),
        };
        match e.code {
            // KILL QUERY, and the time limits of MySQL and MariaDB.
            1317 | 3024 | 1969 => Self::Stopped,
            1045 | 1698 => Self::SignInRefused(e.message),
            1049 => Self::NoSuchDatabase(e.message),
            1129 | 1130 => Self::AddressRefused(e.message),
            1040 | 1203 | 1226 => Self::Full(e.message),
            1053 => Self::NotReady(e.message),
            3159 => Self::SslNeeded,
            1044 | 1142 | 1143 | 1227 | 1370 => Self::NoPermission(e.message),
            // The message has the row's value in it.
            1062 | 1586 => Self::Database("a row with the same unique value already exists".into()),
            1205 | 1213 => {
                Self::Database("someone else is changing these rows right now; try again in a moment".into())
            }
            1792 => Self::OnlyReads,
            _ => Self::Database(e.message),
        }
    }
}

impl Mysql {
    pub async fn connect(to: &Connection) -> Result<Self> {
        let link = Link::read(to.link.text())?;
        let name = link.name.clone().ok_or(Error::NoDatabaseName)?;
        let (host, port) = (link.host.clone(), link.port);
        let password = to.password.as_ref().map(|p| p.text().to_owned()).or(link.password);
        let mut opts = OptsBuilder::default()
            .ip_or_hostname(host.trim_matches(['[', ']']))
            .tcp_port(port)
            .user(link.user)
            .pass(password)
            .db_name(Some(&name))
            // It would switch to a socket file by itself.
            .prefer_socket(false)
            // Notices a dead network instead of waiting for hours.
            .tcp_keepalive(Some(LIMIT))
            .client_found_rows(true);
        let mut source = format!("mysql://{host}:{port}/{name}");
        let tunnel = match &to.place {
            Place::Local => {
                if !is_local(&host) {
                    return Err(Error::NotLocal(host));
                }
                if link.ssl {
                    return Err(Error::BadLink("it asks for SSL, so choose Online instead".into()));
                }
                None
            }
            Place::Online(ssl) => {
                opts = opts.ssl_opts(ssl_opts(ssl, link.must_check, &host)?);
                None
            }
            Place::Ssh { server, ssl } => {
                match ssl {
                    Some(ssl) => opts = opts.ssl_opts(ssl_opts(ssl, link.must_check, &host)?),
                    None if link.ssl => return Err(Error::SslWanted),
                    None => {}
                }
                let tunnel = Tunnel::open(server).await?;
                source = format!("{source} {tunnel}");
                Some((Arc::new(tunnel), host, port))
            }
        };
        let route = Route { opts: opts.into(), tunnel };
        let mut conn = route.connect().await?;
        let version: String = in_time(conn.query_first("SELECT VERSION()")).await??.unwrap_or_default();
        let maria = version.contains("MariaDB");
        // Fixed settings make the text form of a value the same every time.
        let fresh = if !maria && conn.server_version().0 >= 8 {
            ", SESSION information_schema_stats_expiry = 0"
        } else {
            ""
        };
        in_time(conn.query_drop(format!(
            "SET SESSION sql_mode = '{MODE}', SESSION time_zone = '+00:00',
                 SESSION innodb_lock_wait_timeout = 5, SESSION lock_wait_timeout = 5{fresh}"
        )))
        .await??;
        let id = conn.id();
        Ok(Self { conn: Some(conn), source, maria, route, id })
    }

    pub fn is_closed(&self) -> bool {
        self.conn.is_none()
    }

    pub async fn answers(&mut self) -> bool {
        let Some(mut conn) = self.conn.take() else { return false };
        let alive = matches!(tokio::time::timeout(SIGN, conn.ping()).await, Ok(Ok(())));
        if alive {
            self.conn = Some(conn);
        }
        alive
    }

    pub fn stopper(&self) -> Stopper {
        Stopper { route: self.route.clone(), id: self.id }
    }

    /// Takes the connection and starts a transaction.
    async fn start(&mut self, writes: bool, seconds: u32) -> Result<Session> {
        let mut conn = self
            .conn
            .take()
            .ok_or_else(|| Error::Database("the connection to the database was lost".into()))?;
        let limit = if self.maria {
            format!("max_statement_time = {seconds}")
        } else {
            format!("max_execution_time = {}", seconds * 1000)
        };
        conn.query_drop(format!("SET SESSION {limit}")).await?;
        if writes {
            // Each statement sees what others have saved by then. The rows
            // that matter are locked first.
            conn.query_drop("SET TRANSACTION ISOLATION LEVEL READ COMMITTED").await?;
            conn.query_drop("START TRANSACTION READ WRITE").await?;
        } else {
            conn.query_drop("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ").await?;
            conn.query_drop("START TRANSACTION READ ONLY").await?;
        }
        Ok(Session { conn, maria: self.maria, stopper: Some(self.stopper()) })
    }

    /// Ends the transaction, and keeps the connection if it still works.
    async fn end<T>(&mut self, mut session: Session, done: Result<T>) -> Result<T> {
        if matches!(tokio::time::timeout(SIGN, session.conn.query_drop("ROLLBACK")).await, Ok(Ok(()))) {
            self.conn = Some(session.conn);
        }
        done
    }

    pub async fn databases(&mut self) -> Result<Vec<String>> {
        let mut session = self.start(false, 20).await?;
        let sql = "SELECT CAST(schema_name AS CHAR) FROM information_schema.schemata
                   WHERE LOWER(schema_name) NOT IN
                         ('information_schema', 'mysql', 'performance_schema', 'sys')
                   ORDER BY 1";
        let done = session.conn.query(sql).await.map_err(Error::from);
        self.end(session, done).await
    }

    pub async fn tables(&mut self) -> Result<Vec<TableInfo>> {
        let mut session = self.start(false, 20).await?;
        let done = session.tables().await;
        self.end(session, done).await
    }

    pub async fn browse(&mut self, look: &Look) -> Result<Page> {
        let mut session = self.start(false, 20).await?;
        let done = session.browse(look).await;
        self.end(session, done).await
    }

    pub async fn count(&mut self, look: &Look) -> Result<Count> {
        let mut session = self.start(false, 5).await?;
        let done = session.count(look).await;
        self.end(session, done).await
    }

    pub async fn execute_change(&mut self, sql: &str) -> Result<u64> {
        // A prepared statement cannot contain a batch. DDL can commit implicitly.
        let mut session = self.start(true, 290).await?;
        let done = async {
            let conn = &mut session.conn;
            let statement = conn.prep(sql).await?;
            if statement.num_columns() != 0 {
                return Err(Error::BadChange("remove RETURNING and run a separate SELECT".into()));
            }
            let uncertain = |e| match e {
                mysql_async::Error::Io(e) => Error::Unclear(e.to_string()),
                e => Error::from(e),
            };
            conn.exec_drop(&statement, ()).await.map_err(uncertain)?;
            let count = conn.affected_rows();
            conn.query_drop("COMMIT").await.map_err(uncertain)?;
            Ok(count)
        }
        .await;
        self.end(session, done).await
    }

    pub async fn query(&mut self, sql: &str, full: bool) -> Result<Page> {
        let sql = reads(sql)?;
        let limit = if full { MAX_ROWS } else { MAX_RESULT };
        let mut session = self.start(false, 30).await?;
        let done = session.query(sql, limit).await;
        let (headings, mut rows) = self.end(session, done).await?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let fields = headings
            .iter()
            .map(|h| Field {
                name: h.name_str().into_owned(),
                kind: kind_name(h).into(),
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
        let rows = rows
            .into_iter()
            .map(|r| {
                let cells = headings.iter().zip(r).map(|(h, v)| Cell::new(result(h, v), false, full));
                PageRow { key: vec![], cells: cells.collect() }
            })
            .collect();
        Ok(Page { fields, rows, more, locked: Some("this is the result of a query".into()) })
    }

    pub async fn query_value(&mut self, sql: &str, row: usize, column: usize) -> Result<Option<String>> {
        let sql = reads(sql)?;
        let mut session = self.start(false, 30).await?;
        let done = session.query(sql, row + 1).await;
        let (headings, mut rows) = self.end(session, done).await?;
        let heading = headings.get(column).ok_or_else(|| Error::NotFound("this column".into()))?;
        if row >= rows.len() {
            return Err(Error::NotFound("this row".into()));
        }
        let value = rows.swap_remove(row).swap_remove(column);
        Ok(result(heading, value).map(|t| match t.char_indices().nth(MAX_VALUE) {
            Some((end, _)) => t[..end].to_owned(),
            None => t,
        }))
    }

    pub async fn preview(&mut self, change: &Change) -> Result<Vec<RowChange>> {
        let mut session = self.start(false, 60).await?;
        let done = session.preview(change).await;
        self.end(session, done).await
    }

    pub async fn apply(&mut self, journal: &Journal, entry: Entry) -> Result<Entry> {
        let mut session = self.start(true, 60).await?;
        let done = session.apply(journal, entry).await;
        self.end(session, done).await
    }

    pub async fn undo(&mut self, journal: &Journal, entry: Entry) -> Result<Entry> {
        let mut session = self.start(true, 60).await?;
        // A date that older settings let in, like February 30, has to fit again.
        let done = match session.mode(&format!("{MODE},ALLOW_INVALID_DATES")).await {
            Ok(()) => session.undo(journal, entry).await,
            Err(e) => Err(e),
        };
        if session.mode(MODE).await.is_err() {
            // Whatever happened to the change, this connection is no good.
            return done;
        }
        self.end(session, done).await
    }
}

/// Which way rows were written.
#[derive(Clone, Copy, PartialEq)]
enum Written {
    Inserted,
    Updated,
    Deleted,
}

/// The connection during one transaction.
struct Session {
    conn: Conn,
    maria: bool,
    stopper: Option<Stopper>,
}

impl Session {
    async fn mode(&mut self, mode: &str) -> Result<()> {
        Ok(self.conn.query_drop(format!("SET SESSION sql_mode = '{mode}'")).await?)
    }

    async fn all(&mut self, sql: &str, values: Vec<Raw>) -> Result<Vec<Vec<Raw>>> {
        let found: Vec<Found> = self.conn.exec(sql, params(values)).await?;
        Ok(found.into_iter().map(Found::unwrap).collect())
    }

    async fn tables(&mut self) -> Result<Vec<TableInfo>> {
        let rows = self
            .all(
                "SELECT TABLE_NAME, TABLE_TYPE, IF(TABLE_TYPE = 'VIEW', NULL, TABLE_ROWS)
                 FROM information_schema.TABLES
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_TYPE IN ('BASE TABLE', 'VIEW', 'SYSTEM VERSIONED')
                 ORDER BY 1",
                vec![],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|r| TableInfo {
                schema: None,
                name: word(&r[0]),
                view: word(&r[1]) == "VIEW",
                about: word(&r[2]).parse().ok(),
            })
            .collect())
    }

    async fn browse(&mut self, look: &Look) -> Result<Page> {
        let (table, locked) = self.table(look.schema.as_deref(), &look.table).await?;
        let mut values = vec![];
        let from = self.matching(&table, look, &mut values).await?;
        let mut order = vec![];
        for sort in &look.sort {
            table.column(&sort.field)?;
            order.push(format!("t.{}{}", quote(&sort.field), if sort.down { " DESC" } else { "" }));
        }
        // Without a full order, rows could show up on two pages or on none.
        order.extend(table.key.iter().map(|k| format!("t.{}", quote(k))));
        let order = if order.is_empty() { String::new() } else { format!("ORDER BY {}", order.join(", ")) };
        let key: Vec<&Column> = table.key.iter().map(|k| table.column(k)).collect::<Result<_>>()?;
        let mut shown: Vec<_> = key.iter().map(|c| c.read()).collect();
        shown.extend(table.columns.iter().map(|c| if look.full { c.read() } else { c.read_start() }));
        let limit = look.limit();
        let sql = format!(
            "SELECT {} FROM {from} {order} LIMIT {} OFFSET {}",
            shown.join(", "),
            limit + 1,
            look.offset
        );
        let mut found = self.all(&sql, values).await?;
        let more = found.len() > limit;
        found.truncate(limit);
        let rows = found
            .into_iter()
            .map(|r| {
                let mut r = r.into_iter();
                let key = key.iter().zip(r.by_ref()).filter_map(|(c, v)| c.show(v)).collect();
                let cells = table.columns.iter().zip(r).map(|(c, v)| Cell::new(c.show(v), false, look.full));
                PageRow { key, cells: cells.collect() }
            })
            .collect();
        Ok(Page { fields: self.fields(&table).await?, rows, more, locked: locked.map(|e| e.to_string()) })
    }

    async fn count(&mut self, look: &Look) -> Result<Count> {
        let (table, _) = self.table(look.schema.as_deref(), &look.table).await?;
        let mut values = vec![];
        let from = self.matching(&table, look, &mut values).await?;
        let sql = format!("SELECT COUNT(*) FROM (SELECT 1 FROM {from} LIMIT {}) c", MAX_COUNT + 1);
        let found = self.all(&sql, values).await?;
        Ok(Count::new(found.first().and_then(|r| word(&r[0]).parse().ok()).unwrap_or(0)))
    }

    /// At most one row more than the limit.
    async fn query(&mut self, sql: &str, limit: usize) -> Result<(Arc<[Heading]>, Vec<Vec<Raw>>)> {
        self.conn.query_drop(format!("SET SESSION sql_select_limit = {}", limit + 1)).await?;
        let done = self.query_some(sql, limit).await;
        self.conn.query_drop("SET SESSION sql_select_limit = DEFAULT").await?;
        done
    }

    async fn query_some(&mut self, sql: &str, limit: usize) -> Result<(Arc<[Heading]>, Vec<Vec<Raw>>)> {
        // Always as a prepared statement: the server takes only one of those
        // at a time, so nothing can follow the query.
        let mut answer = self.conn.exec_iter(sql, Params::Empty).await?;
        let headings = answer.columns().filter(|c| !c.is_empty()).ok_or(Error::OnlyReads)?;
        let mut rows = vec![];
        while let Some(row) = answer.next().await? {
            rows.push(row.unwrap());
            if rows.len() > limit {
                // Its own LIMIT can be higher than ours. The rest would have
                // to be received before the connection can be used again.
                if let Some(stopper) = self.stopper.take() {
                    stopper.stop().await?;
                }
                let _ = answer.drop_result().await;
                break;
            }
        }
        Ok((headings, rows))
    }

    async fn preview(&mut self, change: &Change) -> Result<Vec<RowChange>> {
        let table = self.load(change).await?;
        match &change.action {
            Action::Update { filter, set } => {
                table.can_set(set.keys())?;
                self.no_triggers(&table, Written::Updated).await?;
                let new = self.shown(&table, set).await?;
                let changes: Vec<_> = self
                    .find(&table, filter)
                    .await?
                    .into_iter()
                    .filter_map(|before| rows::edited(table.key_of(&before), before, new.clone()))
                    .collect();
                self.no_cascades(
                    &table,
                    Written::Updated,
                    &changes,
                    &set.keys().map(String::as_str).collect::<Vec<_>>(),
                )
                .await?;
                Ok(changes)
            }
            Action::Delete { filter } => {
                self.no_triggers(&table, Written::Deleted).await?;
                let changes: Vec<_> = self
                    .find(&table, filter)
                    .await?
                    .into_iter()
                    .map(|row| RowChange {
                        key: table.key_of(&row),
                        before: Some(Image::Row(row)),
                        after: None,
                    })
                    .collect();
                self.no_cascades(&table, Written::Deleted, &changes, &[]).await?;
                Ok(changes)
            }
            Action::Edit { rows } => {
                self.no_triggers(&table, Written::Updated).await?;
                let keys: Vec<_> = rows.iter().map(|r| r.key.clone()).collect();
                let mut found: HashMap<Vec<String>, Row> = self
                    .find(&table, &Filter::Keys(keys))
                    .await?
                    .into_iter()
                    .map(|row| (table.key_of(&row), row))
                    .collect();
                let mut out = vec![];
                for edit in rows {
                    table.can_set(edit.set.keys())?;
                    let Some(before) = found.remove(&edit.key) else {
                        return Err(Error::Conflict(vec![edit.key.clone()]));
                    };
                    let new = self.shown(&table, &edit.set).await?;
                    out.extend(rows::edited(edit.key.clone(), before, new));
                }
                let mut set: Vec<&str> = rows.iter().flat_map(|r| r.set.keys()).map(String::as_str).collect();
                set.sort_unstable();
                set.dedup();
                self.no_cascades(&table, Written::Updated, &out, &set).await?;
                Ok(out)
            }
            Action::Insert { rows } => {
                self.no_triggers(&table, Written::Inserted).await?;
                let mut out = vec![];
                for row in rows {
                    let row = self.shown(&table, row).await?;
                    table.new_key(&row, 0)?;
                    out.push(RowChange { key: vec![], before: None, after: Some(Image::Row(row)) });
                }
                Ok(out)
            }
        }
    }

    async fn apply(&mut self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let table = self.load(&entry.change).await?;
        let now = self.lock(&table, &entry.rows).await?;
        expect_unchanged(entry.rows.iter().zip(&now).map(|(r, now)| (r, r.before.as_ref(), now.as_ref())))?;

        let approved: Vec<Row> = entry.rows.iter().filter_map(|r| rows::row(&r.after).cloned()).collect();
        let written = match &entry.change.action {
            Action::Update { .. } | Action::Edit { .. } => Written::Updated,
            Action::Delete { .. } => Written::Deleted,
            Action::Insert { .. } => Written::Inserted,
        };
        self.no_triggers(&table, written).await?;
        let set: Vec<String> = rows::asked(&entry).into_iter().map(Into::into).collect();
        let set: Vec<&str> = set.iter().map(String::as_str).collect();
        if written != Written::Inserted {
            self.no_cascades(&table, written, &entry.rows, &set).await?;
        }
        let counts = self.counts().await?;
        match written {
            // Rows edited in different columns get their own old values in the others.
            Written::Updated => self.update(&table, &approved, &set).await?,
            Written::Deleted => self.delete(&table, &entry.rows).await?,
            Written::Inserted => {
                // Rows may leave out different columns, so each keeps its own defaults.
                for (change, new) in entry.rows.iter_mut().zip(&approved) {
                    change.key = self.insert(&table, new).await?;
                }
            }
        }
        self.only_changed(&table, counts, written, entry.rows.len()).await?;

        // Read back what is really there: the undo record must be the truth.
        let stored = self.lock(&table, &entry.rows).await?;
        rows::applied::<Option<String>>(&mut entry, stored)?;
        journal.save(&entry)?;
        self.commit(journal, &entry, None).await?;
        journal.settle(&mut entry, State::Applied)?;
        Ok(entry)
    }

    async fn undo(&mut self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let previous = entry.clone();
        let table = self.load(&entry.change).await?;
        let now = self.lock(&table, &entry.rows).await?;
        expect_unchanged(entry.rows.iter().zip(&now).map(|(r, now)| (r, r.after.as_ref(), now.as_ref())))?;

        let before: Vec<Row> = entry.rows.iter().filter_map(|r| rows::row(&r.before).cloned()).collect();
        let written = match &entry.change.action {
            Action::Update { .. } | Action::Edit { .. } => Written::Updated,
            Action::Delete { .. } => Written::Inserted,
            Action::Insert { .. } => Written::Deleted,
        };
        self.no_triggers(&table, written).await?;
        let changed = rows::changed::<Option<String>>(&entry);
        let changed: Vec<&str> = table
            .columns
            .iter()
            .filter(|c| !c.generated && changed.contains(c.name.as_str()))
            .map(|c| c.name.as_str())
            .collect();
        if written != Written::Inserted {
            self.no_cascades(&table, written, &entry.rows, &changed).await?;
        }
        let counts = self.counts().await?;
        match written {
            Written::Updated => self.update(&table, &before, &changed).await?,
            Written::Inserted => self.restore(&table, &before).await?,
            Written::Deleted => self.delete(&table, &entry.rows).await?,
        }
        self.only_changed(&table, counts, written, entry.rows.len()).await?;

        let restored = self.lock(&table, &entry.rows).await?;
        rows::undone::<Option<String>>(&mut entry, &restored)?;
        entry.state = State::Undoing;
        journal.save(&entry)?;
        self.commit(journal, &entry, Some(&previous)).await?;
        journal.settle(&mut entry, State::Undone)?;
        Ok(entry)
    }

    /// Commits. If the database clearly refused, the record goes back to how it was.
    async fn commit(&mut self, journal: &Journal, entry: &Entry, previous: Option<&Entry>) -> Result<()> {
        let Err(e) = self.conn.query_drop("COMMIT").await else { return Ok(()) };
        if e.is_fatal() {
            return Err(Error::Unclear(e.to_string()));
        }
        match previous {
            Some(previous) => journal.save(previous)?,
            None => journal.discard(entry.id),
        }
        Err(e.into())
    }

    /// A table that can be changed safely.
    async fn load(&mut self, change: &Change) -> Result<Table> {
        match self.table(change.schema.as_deref(), &change.table).await? {
            (table, None) => {
                // Nobody can alter the table from here until the end.
                self.conn.query_drop(format!("SELECT 1 FROM {} LIMIT 0", table.name)).await?;
                Ok(table)
            }
            (_, Some(why)) => Err(why),
        }
    }

    /// Any table or view, and why it can't be changed, if it can't.
    async fn table(&mut self, schema: Option<&str>, name: &str) -> Result<(Table, Option<Error>)> {
        let found = self
            .all(
                "SELECT TABLE_NAME, TABLE_TYPE, COALESCE(ENGINE, ''), DATABASE(), COALESCE(CREATE_OPTIONS, '')
                 FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                vec![name.into()],
            )
            .await?;
        let missing = || Error::NotFound(name.to_owned());
        let found = found.first().ok_or_else(missing)?;
        if schema.is_some_and(|s| !s.is_empty() && s != word(&found[3])) {
            return Err(missing());
        }
        let engine = word(&found[2]);
        // MariaDB counts these once for the whole table and once for its part.
        let counted = if self.maria && word(&found[4]).contains("partitioned") { 2 } else { 1 };
        let mut why = if word(&found[1]) != "BASE TABLE" {
            Some("it is not an ordinary table".to_owned())
        } else if engine != "InnoDB" {
            Some(format!("it is kept by the {engine} engine, which can't take a half-done change back"))
        } else {
            None
        };
        let columns: Vec<Column> = self
            .all(
                "SELECT COLUMN_NAME, DATA_TYPE, COLUMN_TYPE, NUMERIC_PRECISION, NUMERIC_SCALE,
                        DATETIME_PRECISION, COALESCE(GENERATION_EXPRESSION, ''), IS_NULLABLE, COLUMN_DEFAULT,
                        EXTRA, CHARACTER_MAXIMUM_LENGTH
                 FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?
                 ORDER BY ORDINAL_POSITION",
                vec![name.into()],
            )
            .await?
            .iter()
            .map(|r| {
                let extra = word(&r[9]).to_lowercase();
                let default = !matches!(r[8], Raw::NULL) && word(&r[8]) != "NULL";
                let auto = extra.contains("auto_increment");
                Column {
                    name: word(&r[0]),
                    ty: word(&r[2]),
                    kind: Kind::of(&word(&r[1]).to_lowercase(), r, self.maria),
                    generated: !word(&r[6]).is_empty(),
                    auto,
                    can_be_empty: word(&r[7]) == "YES",
                    has_default: default || auto || extra.contains("default_generated"),
                }
            })
            .collect();
        let key: Vec<String> = self
            .all(
                "SELECT COLUMN_NAME FROM information_schema.STATISTICS
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND INDEX_NAME = 'PRIMARY'
                 ORDER BY SEQ_IN_INDEX",
                vec![name.into()],
            )
            .await?
            .iter()
            .map(|r| word(&r[0]))
            .collect();
        if key.is_empty() {
            why = why.or(Some("it has no primary key, so its rows can't be told apart".into()));
        }
        let why = why.map(|why| Error::Unsupported(name.to_owned(), why));
        Ok((Table { name: quote(name), label: name.to_owned(), columns, key, counted }, why))
    }

    /// What a person needs to know about each column.
    async fn fields(&mut self, table: &Table) -> Result<Vec<Field>> {
        let mut targets: HashMap<String, Target> = self
            .all(
                "SELECT MIN(COLUMN_NAME), MIN(REFERENCED_TABLE_NAME), MIN(REFERENCED_COLUMN_NAME)
                 FROM information_schema.KEY_COLUMN_USAGE
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND REFERENCED_TABLE_SCHEMA = DATABASE()
                 GROUP BY CONSTRAINT_NAME HAVING COUNT(*) = 1",
                vec![table.label.as_str().into()],
            )
            .await?
            .iter()
            .map(|r| (word(&r[0]), Target { schema: String::new(), table: word(&r[1]), field: word(&r[2]) }))
            .collect();
        Ok(table
            .columns
            .iter()
            .map(|c| Field {
                name: c.name.clone(),
                kind: c.ty.clone(),
                key: table.key.contains(&c.name),
                can_be_empty: c.can_be_empty,
                has_default: c.has_default,
                generated: c.generated,
                text: matches!(c.kind, Kind::Text { .. }),
                ordered: !matches!(c.kind, Kind::Json | Kind::Shape),
                choices: if let Kind::Enum(all) = &c.kind { all.clone() } else { vec![] },
                points_to: targets.remove(&c.name),
            })
            .collect())
    }

    /// `table t WHERE …` for what someone is looking at.
    async fn matching(&mut self, table: &Table, look: &Look, values: &mut Vec<Raw>) -> Result<String> {
        let mut all = vec![];
        let tests = self.tests(table, &look.conditions, values).await?;
        if !tests.is_empty() {
            all.push(format!("({})", tests.join(if look.any { " OR " } else { " AND " })));
        }
        let search = look.search.trim();
        if !search.is_empty() && !table.columns.is_empty() {
            let any: Vec<_> = table.columns.iter().map(Column::has_text).collect();
            values.extend(any.iter().map(|_| Raw::from(search)));
            all.push(format!("({})", any.join(" OR ")));
        }
        if let Some(keys) = &look.keys {
            all.push(table.has_key(keys, values)?);
        }
        Ok(format!("{} t WHERE {}", table.name, if all.is_empty() { "1".into() } else { all.join(" AND ") }))
    }

    /// One test per condition, with `t` as the table.
    async fn tests(
        &mut self,
        table: &Table,
        conditions: &[Condition],
        values: &mut Vec<Raw>,
    ) -> Result<Vec<String>> {
        let mut tests = vec![];
        for c in conditions {
            let column = table.column(&c.field)?;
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
                    values.push(part.as_str().into());
                    tests.push(column.has_text());
                    continue;
                }
                Test::Equal(v) => ("=", v),
                Test::NotEqual(v) => ("<=>", v),
                Test::Less(v) => ("<", v),
                Test::LessOrEqual(v) => ("<=", v),
                Test::Greater(v) => (">", v),
                Test::GreaterOrEqual(v) => (">=", v),
            };
            let Some(value) = text(value) else {
                return Err(Error::BadChange("use “empty” to look for missing values".into()));
            };
            // A limit keeps all its digits, or `< 1.005` would mean `< 1.01`.
            let value = match column.kind {
                Kind::Decimal { .. } => decimal(&value, 65, 30).ok_or_else(|| column.refuses(&value))?,
                Kind::Date | Kind::Moment(_) | Kind::Time(_) => {
                    let finest = match column.kind {
                        Kind::Time(_) => Kind::Time(6),
                        _ => Kind::Moment(6),
                    };
                    self.clock(&finest, column, &value).await?
                }
                _ => self.canon(column, &value).await?,
            };
            values.push(column.value(Some(&value))?);
            let test = format!("{field} {op} {}", column.kind.compared());
            // Rows without a value also differ from it.
            tests.push(if op == "<=>" { format!("NOT ({test})") } else { test });
        }
        Ok(tests)
    }

    /// The given values the way the database will show them once stored.
    async fn shown(&mut self, table: &Table, values: &BTreeMap<String, Value>) -> Result<Row> {
        let mut out = Row::new();
        for (name, value) in values {
            let column = table.column(name)?;
            if column.generated {
                return Err(calculated(name));
            }
            let value = match text(value) {
                Some(value) => Some(self.canon(column, &value).await?),
                None => None,
            };
            out.insert(name.clone(), value);
        }
        Ok(out)
    }

    /// One value the way the database will show it.
    async fn canon(&mut self, column: &Column, value: &str) -> Result<String> {
        let refuses = || column.refuses(value);
        Ok(match &column.kind {
            Kind::Int { min, max } => {
                let number: i128 = match value.trim() {
                    "true" => 1,
                    "false" => 0,
                    v => v.parse().map_err(|_| refuses())?,
                };
                if number < *min || number > *max {
                    return Err(refuses());
                }
                number.to_string()
            }
            Kind::Decimal { digits, scale } => decimal(value, *digits, *scale).ok_or_else(refuses)?,
            Kind::Float | Kind::Double => {
                let number: f64 = value.trim().parse().map_err(|_| refuses())?;
                if !number.is_finite() || column.kind == Kind::Float && !(number as f32).is_finite() {
                    return Err(refuses());
                }
                if column.kind == Kind::Float { float(number as f32) } else { double(number) }
            }
            Kind::Date | Kind::Moment(_) | Kind::Time(_) => self.clock(&column.kind, column, value).await?,
            Kind::Json => {
                let found = self.all("SELECT CAST(? AS JSON)", vec![value.into()]).await?;
                word(&found[0][0])
            }
            Kind::Enum(all) => {
                all.iter().find(|c| c.to_lowercase() == value.to_lowercase()).ok_or_else(refuses)?.clone()
            }
            Kind::Set(all) => {
                let mut wanted: Vec<_> =
                    value.split(',').filter(|v| !v.is_empty()).map(str::to_lowercase).collect();
                let found: Vec<_> = all
                    .iter()
                    .filter(|c| {
                        let before = wanted.len();
                        wanted.retain(|w| *w != c.to_lowercase());
                        wanted.len() < before
                    })
                    .cloned()
                    .collect();
                if !wanted.is_empty() {
                    return Err(refuses());
                }
                found.join(",")
            }
            Kind::Binary { pad } => {
                let mut bytes = unhex(value).unwrap_or_else(|| value.as_bytes().to_vec());
                if bytes.len() < *pad {
                    bytes.resize(*pad, 0);
                }
                format!("0x{}", hex(&bytes))
            }
            Kind::Shape => {
                let bytes = unhex(value).ok_or_else(refuses)?;
                format!("0x{}", hex(&bytes))
            }
            Kind::Text { fixed: true } => value.trim_end_matches(' ').to_owned(),
            Kind::Uuid => value.to_lowercase(),
            Kind::Text { .. } | Kind::Other => value.to_owned(),
        })
    }

    /// Lets the server read a date or time, and round it to what `kind` holds.
    async fn clock(&mut self, kind: &Kind, column: &Column, value: &str) -> Result<String> {
        let ty = match kind {
            Kind::Moment(n) => format!("DATETIME({n})"),
            Kind::Time(n) => format!("TIME({n})"),
            _ => "DATE".into(),
        };
        let mut found = self.all(&format!("SELECT CAST(? AS {ty})"), vec![value.into()]).await?;
        // What it can't read becomes NULL or is cut off, with only a warning.
        if self.conn.get_warnings() > 0 {
            return Err(column.refuses(value));
        }
        let cell = found.pop().and_then(|mut r| r.pop()).unwrap_or(Raw::NULL);
        kind.show(cell).ok_or_else(|| column.refuses(value))
    }

    async fn find(&mut self, table: &Table, filter: &Filter) -> Result<Vec<Row>> {
        let mut out = vec![];
        let order: Vec<_> = table.key.iter().map(|k| format!("t.{}", quote(k))).collect();
        let order = order.join(", ");
        let select = format!("SELECT {} FROM {} t", table.reads(), table.name);
        if let Filter::Keys(keys) = filter {
            for keys in keys.chunks(MAX_PARAMS / table.key.len()) {
                let mut values = vec![];
                let test = table.has_key(keys, &mut values)?;
                let found = self.all(&format!("{select} WHERE {test} ORDER BY {order}"), values).await?;
                out.extend(found.into_iter().map(|r| table.row(r)));
            }
            return Ok(out);
        }
        let mut values = vec![];
        let tests = match filter {
            Filter::Where(conditions) => self.tests(table, conditions, &mut values).await?.join(" AND "),
            _ => "1".into(),
        };
        let sql = format!("{select} WHERE {tests} ORDER BY {order} LIMIT {}", MAX_ROWS + 1);
        let found = self.all(&sql, values).await?;
        if found.len() > MAX_ROWS {
            return Err(Error::TooManyRows(MAX_ROWS));
        }
        out.extend(found.into_iter().map(|r| table.row(r)));
        Ok(out)
    }

    /// Locks the rows and returns each one's current state, in the same order.
    async fn lock(&mut self, table: &Table, rows: &[RowChange]) -> Result<Vec<Option<Image>>> {
        let keys: Vec<_> = rows.iter().filter(|r| !r.key.is_empty()).map(|r| r.key.clone()).collect();
        let mut found: HashMap<Vec<String>, Row> = HashMap::new();
        for keys in keys.chunks(MAX_PARAMS / table.key.len()) {
            let mut values = vec![];
            let test = table.has_key(keys, &mut values)?;
            let sql = format!("SELECT {} FROM {} t WHERE {test} FOR UPDATE", table.reads(), table.name);
            for row in self.all(&sql, values).await? {
                let row = table.row(row);
                found.insert(table.key_of(&row), row);
            }
        }
        Ok(rows.iter().map(|r| found.remove(&r.key).map(Image::Row)).collect())
    }

    async fn update(&mut self, table: &Table, rows: &[Row], columns: &[&str]) -> Result<()> {
        let columns: Vec<&Column> = columns.iter().map(|c| table.column(c)).collect::<Result<_>>()?;
        let new = |row: &Row| columns.iter().map(|c| c.stored(row)).collect::<Result<Vec<_>>>();
        let Some(first) = rows.first().map(new).transpose()? else { return Ok(()) };
        let mut same = true;
        for row in rows {
            same = same && new(row)? == first;
        }
        let most = if same { MAX_PARAMS / table.key.len() } else { BATCH };
        for rows in rows.chunks(most) {
            let keys: Vec<_> = rows.iter().map(|r| table.key_of(r)).collect();
            let mut values = vec![];
            let mut set = vec![];
            for column in &columns {
                let name = quote(&column.name);
                let mark = column.kind.written();
                if same {
                    values.push(column.stored(&rows[0])?);
                    set.push(format!("t.{name} = {mark}"));
                } else {
                    let mut cases = String::new();
                    for (row, key) in rows.iter().zip(&keys) {
                        let test = table.has_key(std::slice::from_ref(key), &mut values)?;
                        values.push(column.stored(row)?);
                        cases += &format!(" WHEN {test} THEN {mark}");
                    }
                    set.push(format!("t.{name} = CASE{cases} END"));
                }
            }
            let test = table.has_key(&keys, &mut values)?;
            let sql = format!("UPDATE {} t SET {} WHERE {test}", table.name, set.join(", "));
            self.write(&sql, values, rows.len()).await?;
        }
        Ok(())
    }

    async fn delete(&mut self, table: &Table, rows: &[RowChange]) -> Result<()> {
        let keys: Vec<_> = rows.iter().map(|r| r.key.clone()).collect();
        for keys in keys.chunks(MAX_PARAMS / table.key.len()) {
            let mut values = vec![];
            let test = table.has_key(keys, &mut values)?;
            self.write(&format!("DELETE t FROM {} t WHERE {test}", table.name), values, keys.len()).await?;
        }
        Ok(())
    }

    /// Adds one new row and returns its key. Columns left out get their defaults.
    async fn insert(&mut self, table: &Table, row: &Row) -> Result<Vec<String>> {
        let mut names = vec![];
        let mut marks = vec![];
        let mut values = vec![];
        for name in row.keys() {
            let column = table.column(name)?;
            names.push(quote(name));
            marks.push(column.kind.written());
            values.push(column.stored(row)?);
        }
        let sql = format!("INSERT INTO {} ({}) VALUES ({})", table.name, names.join(", "), marks.join(", "));
        self.write(&sql, values, 1).await?;
        table.new_key(row, self.conn.last_insert_id().unwrap_or(0))
    }

    /// Puts deleted rows back with every value they had, including the key.
    async fn restore(&mut self, table: &Table, rows: &[Row]) -> Result<()> {
        let columns: Vec<&Column> = table.columns.iter().filter(|c| !c.generated).collect();
        let names: Vec<_> = columns.iter().map(|c| quote(&c.name)).collect();
        let marks: Vec<_> = columns.iter().map(|c| c.kind.written()).collect();
        let marks = format!("({})", marks.join(", "));
        for rows in rows.chunks((MAX_PARAMS / columns.len()).clamp(1, BATCH)) {
            let mut values = vec![];
            for row in rows {
                for column in &columns {
                    values.push(column.stored(row)?);
                }
            }
            let all = vec![marks.as_str(); rows.len()].join(", ");
            let sql = format!("INSERT INTO {} ({}) VALUES {all}", table.name, names.join(", "));
            self.write(&sql, values, rows.len()).await?;
        }
        Ok(())
    }

    async fn write(&mut self, sql: &str, values: Vec<Raw>, rows: usize) -> Result<()> {
        self.conn.exec_drop(sql, params(values)).await?;
        if self.conn.affected_rows() == rows as u64 { Ok(()) } else { Err(Error::ResultDiffers) }
    }

    /// Refuses if saving or undoing this would set off a trigger: what one does
    /// in other tables can't be seen from here.
    async fn no_triggers(&mut self, table: &Table, written: Written) -> Result<()> {
        let events = match written {
            Written::Updated => "'UPDATE'",
            // One undoes the other.
            Written::Inserted | Written::Deleted => "'INSERT', 'DELETE'",
        };
        let found = self
            .all(
                &format!(
                    "SELECT TRIGGER_NAME FROM information_schema.TRIGGERS
                     WHERE EVENT_OBJECT_SCHEMA = DATABASE() AND EVENT_OBJECT_TABLE = ?
                           AND EVENT_MANIPULATION IN ({events}) LIMIT 1"
                ),
                vec![table.label.as_str().into()],
            )
            .await?;
        match found.first() {
            Some(r) => Err(Error::SideEffects(format!("whatever the trigger “{}” does", word(&r[0])))),
            None => Ok(()),
        }
    }

    /// Refuses if rows of other tables would be deleted or altered along with
    /// these. InnoDB does that without counting it anywhere.
    async fn no_cascades(
        &mut self,
        table: &Table,
        written: Written,
        rows: &[RowChange],
        set: &[&str],
    ) -> Result<()> {
        let found = self
            .all(
                "SELECT k.TABLE_SCHEMA, k.TABLE_NAME, k.CONSTRAINT_NAME, k.COLUMN_NAME, k.REFERENCED_COLUMN_NAME,
                        r.DELETE_RULE, r.UPDATE_RULE
                 FROM information_schema.KEY_COLUMN_USAGE k
                 JOIN information_schema.REFERENTIAL_CONSTRAINTS r
                      ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME
                         AND r.TABLE_NAME = k.TABLE_NAME
                 WHERE k.REFERENCED_TABLE_SCHEMA = DATABASE() AND k.REFERENCED_TABLE_NAME = ?",
                vec![table.label.as_str().into()],
            )
            .await?;
        let mut pointing: BTreeMap<[String; 3], Vec<(String, String)>> = BTreeMap::new();
        for r in &found {
            let rule = word(&r[if written == Written::Deleted { 5 } else { 6 }]);
            if !matches!(rule.as_str(), "RESTRICT" | "NO ACTION") {
                pointing
                    .entry([word(&r[0]), word(&r[1]), word(&r[2])])
                    .or_default()
                    .push((word(&r[3]), word(&r[4])));
            }
        }
        for ([schema, child, _], columns) in pointing {
            if written == Written::Updated && !columns.iter().any(|(_, to)| set.contains(&to.as_str())) {
                continue;
            }
            let on: Vec<_> =
                columns.iter().map(|(from, to)| format!("c.{} = t.{}", quote(from), quote(to))).collect();
            for rows in rows.chunks(MAX_PARAMS / table.key.len()) {
                let keys: Vec<_> = rows.iter().map(|r| r.key.clone()).collect();
                let mut values = vec![];
                let test = table.has_key(&keys, &mut values)?;
                let sql = format!(
                    "SELECT 1 FROM {} t JOIN {}.{} c ON {} WHERE {test} LIMIT 1",
                    table.name,
                    quote(&schema),
                    quote(&child),
                    on.join(" AND ")
                );
                if !self.all(&sql, values).await?.is_empty() {
                    return Err(Error::SideEffects(format!("rows of {child} that point to these")));
                }
            }
        }
        Ok(())
    }

    /// Rows inserted, updated and deleted by this session so far, and what
    /// asking for that adds to it.
    async fn counts(&mut self) -> Result<[[i64; 3]; 2]> {
        let first = self.count_writes().await?;
        let second = self.count_writes().await?;
        Ok([second, std::array::from_fn(|i| second[i] - first[i])])
    }

    async fn count_writes(&mut self) -> Result<[i64; 3]> {
        let mut out = [0; 3];
        let names = ["Handler_write", "Handler_update", "Handler_delete"];
        for r in self.all("SHOW SESSION STATUS LIKE 'Handler_%'", vec![]).await? {
            if let Some(i) = names.iter().position(|n| *n == word(&r[0])) {
                out[i] = word(&r[1]).parse().unwrap_or(0);
            }
        }
        Ok(out)
    }

    /// Refuses if anything other than the expected rows was written, for
    /// example by a trigger that this user isn't allowed to see.
    async fn only_changed(
        &mut self,
        table: &Table,
        [before, asking]: [[i64; 3]; 2],
        written: Written,
        rows: usize,
    ) -> Result<()> {
        let now = self.count_writes().await?;
        let rows = rows as i64 * table.counted;
        let expected = match written {
            Written::Inserted => [rows, 0, 0],
            Written::Updated => [0, rows, 0],
            Written::Deleted => [0, 0, rows],
        };
        let real: [i64; 3] = std::array::from_fn(|i| now[i] - before[i] - asking[i]);
        if real == expected {
            Ok(())
        } else {
            Err(Error::SideEffects(format!("something besides these rows of {}", table.label)))
        }
    }
}

fn params(values: Vec<Raw>) -> Params {
    if values.is_empty() { Params::Empty } else { Params::Positional(values) }
}

struct Table {
    /// Quoted and ready for SQL.
    name: String,
    label: String,
    columns: Vec<Column>,
    key: Vec<String>,
    /// How often the server counts each written row.
    counted: i64,
}

struct Column {
    name: String,
    /// As the database calls it.
    ty: String,
    kind: Kind,
    generated: bool,
    /// Counts up by itself.
    auto: bool,
    can_be_empty: bool,
    has_default: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// Also `BIT` and `YEAR`.
    Int {
        min: i128,
        max: i128,
    },
    Decimal {
        digits: usize,
        scale: usize,
    },
    Float,
    Double,
    Date,
    /// `DATETIME` or `TIMESTAMP`, with this many digits after the second.
    Moment(usize),
    Time(usize),
    /// `CHAR` loses spaces at its end.
    Text {
        fixed: bool,
    },
    /// `BINARY` is filled up with zeros.
    Binary {
        pad: usize,
    },
    /// Geometry and vectors, as their bytes.
    Shape,
    Json,
    Enum(Vec<String>),
    Set(Vec<String>),
    Uuid,
    Other,
}

impl Kind {
    fn of(name: &str, r: &[Raw], maria: bool) -> Self {
        let number = |i: usize| word(&r[i]).parse::<usize>().unwrap_or(0);
        let ty = word(&r[2]);
        let int = |bits: u32| {
            if ty.to_lowercase().contains("unsigned") {
                Self::Int { min: 0, max: (1 << bits) - 1 }
            } else {
                Self::Int { min: -(1 << (bits - 1)), max: (1 << (bits - 1)) - 1 }
            }
        };
        match name {
            "tinyint" => int(8),
            "smallint" => int(16),
            "mediumint" => int(24),
            "int" | "integer" => int(32),
            "bigint" => int(64),
            "bit" => Self::Int { min: 0, max: (1 << number(3).clamp(1, 64)) - 1 },
            "year" => Self::Int { min: 0, max: 2155 },
            "decimal" | "numeric" => Self::Decimal { digits: number(3), scale: number(4) },
            "float" => Self::Float,
            "double" | "real" => Self::Double,
            "date" => Self::Date,
            "datetime" | "timestamp" => Self::Moment(number(5)),
            "time" => Self::Time(number(5)),
            "char" => Self::Text { fixed: true },
            "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => Self::Text { fixed: false },
            "binary" => Self::Binary { pad: number(10) },
            "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" => Self::Binary { pad: 0 },
            "json" if !maria => Self::Json,
            "enum" => Self::Enum(choices(&ty)),
            "set" => Self::Set(choices(&ty)),
            "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
            | "multipolygon" | "geometrycollection" | "geomcollection" | "vector" => Self::Shape,
            "uuid" => Self::Uuid,
            _ => Self::Other,
        }
    }

    fn hidden(&self) -> bool {
        matches!(self, Self::Binary { .. } | Self::Shape)
    }

    /// Where a value goes when it is stored.
    fn written(&self) -> &'static str {
        match self {
            Self::Binary { .. } | Self::Shape => "UNHEX(?)",
            Self::Json => "CAST(? AS JSON)",
            _ => "?",
        }
    }

    /// Where a value goes when it is compared. Without the cast, a decimal
    /// number would be compared as a less exact one.
    fn compared(&self) -> &'static str {
        match self {
            Self::Decimal { .. } => "CAST(? AS DECIMAL(65,30))",
            Self::Date | Self::Moment(_) => "CAST(? AS DATETIME(6))",
            Self::Time(_) => "CAST(? AS TIME(6))",
            other => other.written(),
        }
    }

    /// What came from the database, as text that reads back as the same value.
    fn show(&self, value: Raw) -> Option<String> {
        Some(match (self, value) {
            (_, Raw::NULL) => return None,
            (Self::Binary { .. } | Self::Shape, value) => format!("0x{}", word(&value).to_lowercase()),
            (Self::Int { .. }, Raw::Bytes(b)) if b.len() <= 8 => bits(&b),
            (Self::Date, Raw::Date(y, m, d, ..)) => format!("{y:04}-{m:02}-{d:02}"),
            (Self::Moment(n), value @ Raw::Date(..)) | (Self::Time(n), value @ Raw::Time(..)) => {
                moment(&value, *n)
            }
            (_, value) => plain(value),
        })
    }
}

impl Column {
    fn read(&self) -> String {
        let name = format!("t.{}", quote(&self.name));
        if self.kind.hidden() { format!("HEX({name})") } else { name }
    }

    /// Only as much as a list shows.
    fn read_start(&self) -> String {
        match self.kind {
            Kind::Binary { .. } | Kind::Shape | Kind::Text { .. } => {
                format!("LEFT({}, {})", self.read(), SHOWN + 1)
            }
            Kind::Json => format!("LEFT(CAST({} AS CHAR), {})", self.read(), SHOWN + 1),
            _ => self.read(),
        }
    }

    fn show(&self, value: Raw) -> Option<String> {
        self.kind.show(value)
    }

    /// Compares plain text, so `%` and `_` have no special meaning.
    fn has_text(&self) -> String {
        let value = match &self.kind {
            Kind::Binary { .. } | Kind::Shape => format!("CONCAT('0x', {})", self.read()),
            Kind::Int { .. } if self.ty.to_lowercase().starts_with("bit") => format!("{} + 0", self.read()),
            _ => self.read(),
        };
        format!("LOCATE(LOWER(?), LOWER(CAST({value} AS CHAR CHARACTER SET utf8mb4))) > 0")
    }

    fn refuses(&self, value: &str) -> Error {
        let short: String = value.chars().take(60).collect();
        Error::BadChange(format!("“{short}” doesn't fit in the column {}, which is {}", self.name, self.ty))
    }

    /// This column of a row, for sending.
    fn stored(&self, row: &Row) -> Result<Raw> {
        self.value(row.get(&self.name).and_then(Option::as_deref))
    }

    /// A value as `show` made it, for sending.
    fn value(&self, text: Option<&str>) -> Result<Raw> {
        let Some(text) = text else { return Ok(Raw::NULL) };
        let refuses = || self.refuses(text);
        Ok(match self.kind {
            Kind::Int { .. } => match text.parse::<i64>() {
                Ok(n) => Raw::Int(n),
                Err(_) => Raw::UInt(text.parse().map_err(|_| refuses())?),
            },
            Kind::Float => Raw::Double(text.parse::<f32>().map_err(|_| refuses())?.into()),
            Kind::Double => Raw::Double(text.parse().map_err(|_| refuses())?),
            Kind::Binary { .. } | Kind::Shape => text.strip_prefix("0x").ok_or_else(refuses)?.into(),
            _ => text.into(),
        })
    }
}

impl Table {
    fn column(&self, name: &str) -> Result<&Column> {
        self.columns.iter().find(|c| c.name == name).ok_or_else(|| Error::NotFound(format!("column {name}")))
    }

    fn reads(&self) -> String {
        self.columns.iter().map(Column::read).collect::<Vec<_>>().join(", ")
    }

    fn row(&self, values: Vec<Raw>) -> Row {
        self.columns.iter().zip(values).map(|(c, v)| (c.name.clone(), c.show(v))).collect()
    }

    fn key_of(&self, row: &Row) -> Vec<String> {
        self.key.iter().filter_map(|k| row.get(k).cloned().flatten()).collect()
    }

    fn can_set<'a>(&self, names: impl Iterator<Item = &'a String>) -> Result<()> {
        for name in names {
            if self.column(name)?.generated || self.key.contains(name) {
                return Err(Error::Unsupported(
                    format!("column {name}"),
                    "it is a key or is calculated by the database".into(),
                ));
            }
        }
        Ok(())
    }

    /// The key a new row gets. MySQL only tells about a number it counted up.
    fn new_key(&self, row: &Row, counted: u64) -> Result<Vec<String>> {
        self.key
            .iter()
            .map(|k| match row.get(k) {
                Some(Some(value)) => Ok(value.clone()),
                _ if self.column(k)?.auto => Ok(counted.to_string()),
                _ => Err(Error::BadChange(format!("a new row needs a value for its key, {k}"))),
            })
            .collect()
    }

    /// Tests for one of these keys.
    fn has_key(&self, keys: &[Vec<String>], values: &mut Vec<Raw>) -> Result<String> {
        if self.key.is_empty() || keys.iter().any(|k| k.len() != self.key.len()) {
            return Err(Error::BadChange("a row was named without its whole key".into()));
        }
        if keys.is_empty() {
            return Ok("0".into());
        }
        let columns: Vec<&Column> = self.key.iter().map(|k| self.column(k)).collect::<Result<_>>()?;
        for key in keys {
            for (column, part) in columns.iter().zip(key) {
                values.push(column.value(Some(part))?);
            }
        }
        let names: Vec<_> = columns.iter().map(|c| format!("t.{}", quote(&c.name))).collect();
        let marks: Vec<_> = columns.iter().map(|c| c.kind.compared()).collect();
        let (names, marks) = if let ([name], [mark]) = (&names[..], &marks[..]) {
            (name.clone(), (*mark).to_owned())
        } else {
            (format!("({})", names.join(", ")), format!("({})", marks.join(", ")))
        };
        Ok(format!("{names} IN ({})", vec![marks.as_str(); keys.len()].join(", ")))
    }
}

fn calculated(name: &str) -> Error {
    Error::Unsupported(format!("column {name}"), "it is calculated by the database".into())
}

/// A name or number from the database's own tables.
fn word(value: &Raw) -> String {
    match value {
        Raw::NULL => String::new(),
        Raw::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        other => plain(other.clone()),
    }
}

/// A value whose type doesn't need special care.
fn plain(value: Raw) -> String {
    match value {
        Raw::NULL => String::new(),
        Raw::Bytes(b) => String::from_utf8(b).unwrap_or_else(|e| format!("0x{}", hex(e.as_bytes()))),
        Raw::Int(n) => n.to_string(),
        Raw::UInt(n) => n.to_string(),
        Raw::Float(n) => float(n),
        Raw::Double(n) => double(n),
        value => moment(&value, 6),
    }
}

/// The shortest text that reads back as the same number.
fn double(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 && !(n == 0.0 && n.is_sign_negative()) {
        format!("{n:.0}")
    } else {
        format!("{n:?}")
    }
}

fn float(n: f32) -> String {
    if n.fract() == 0.0 && n.abs() < 1e7 && !(n == 0.0 && n.is_sign_negative()) {
        format!("{n:.0}")
    } else {
        format!("{n:?}")
    }
}

/// A date with a time, or a time, with this many digits after the second.
fn moment(value: &Raw, digits: usize) -> String {
    let (mut text, micros) = match value {
        Raw::Date(y, mo, d, h, mi, s, micros) => {
            (format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}"), *micros)
        }
        Raw::Time(negative, d, h, mi, s, micros) => {
            let sign = if *negative { "-" } else { "" };
            (format!("{sign}{:02}:{mi:02}:{s:02}", d * 24 + u32::from(*h)), *micros)
        }
        other => return word(other),
    };
    if digits > 0 {
        text += &format!(".{micros:06}")[..=digits.min(6)];
    }
    text
}

/// `BIT` comes as bytes, the highest first.
fn bits(bytes: &[u8]) -> String {
    bytes.iter().fold(0u64, |n, b| n << 8 | u64::from(*b)).to_string()
}

/// A decimal number rounded half away from zero, as MySQL does. `None` if it
/// isn't a number or doesn't fit.
fn decimal(text: &str, digits: usize, scale: usize) -> Option<String> {
    let text = text.trim();
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (number, power) = match rest.split_once(['e', 'E']) {
        Some((number, power)) => (number, power.parse::<i32>().ok()?),
        None => (rest, 0),
    };
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    let all: Vec<u8> = whole.bytes().chain(part.bytes()).collect();
    if all.is_empty() || !all.iter().all(u8::is_ascii_digit) || power.abs() > 100 {
        return None;
    }
    // Where the point goes, counted from the left.
    let point = whole.len() as i32 + power;
    let digit = |i: i32| usize::try_from(i).ok().and_then(|i| all.get(i)).map_or(0, |b| b - b'0');
    let mut kept: Vec<u8> = (point.min(0)..point + scale as i32).map(digit).collect();
    if digit(point + scale as i32) >= 5 {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, 1);
                break;
            }
            i -= 1;
            if kept[i] < 9 {
                kept[i] += 1;
                break;
            }
            kept[i] = 0;
        }
    }
    while kept.len() < scale + 1 {
        kept.insert(0, 0);
    }
    let start = kept.iter().position(|d| *d != 0).unwrap_or(kept.len()).min(kept.len() - scale - 1);
    let kept = &kept[start..];
    let significant = kept.iter().skip_while(|d| **d == 0).count();
    if significant > digits || kept.len() - scale > 1 && kept.len() > digits {
        return None;
    }
    let write = |d: &[u8]| d.iter().map(|d| char::from(b'0' + d)).collect::<String>();
    let (whole, part) = kept.split_at(kept.len() - scale);
    let sign = if negative && significant > 0 { "-" } else { "" };
    Some(if scale == 0 {
        format!("{sign}{}", write(whole))
    } else {
        format!("{sign}{}.{}", write(whole), write(part))
    })
}

/// The values in `enum('a','it''s')`.
fn choices(ty: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = ty.find('(').map_or("", |i| &ty[i + 1..]);
    while let Some(start) = rest.find('\'') {
        rest = &rest[start + 1..];
        let mut value = String::new();
        while let Some(end) = rest.find('\'') {
            value += &rest[..end];
            rest = &rest[end + 1..];
            match rest.strip_prefix('\'') {
                Some(after) => {
                    value.push('\'');
                    rest = after;
                }
                None => break,
            }
        }
        out.push(value);
    }
    out
}

/// One value in the result of a query.
fn result(heading: &Heading, value: Raw) -> Option<String> {
    let digits = usize::from(heading.decimals());
    Some(match (heading.column_type(), value) {
        (_, Raw::NULL) => return None,
        (ColumnType::MYSQL_TYPE_BIT, Raw::Bytes(b)) if b.len() <= 8 => bits(&b),
        (ColumnType::MYSQL_TYPE_GEOMETRY, Raw::Bytes(b)) => format!("0x{}", hex(&b)),
        (ColumnType::MYSQL_TYPE_DATE, Raw::Date(y, m, d, ..)) => format!("{y:04}-{m:02}-{d:02}"),
        (_, value @ (Raw::Date(..) | Raw::Time(..))) => moment(&value, if digits > 6 { 0 } else { digits }),
        (_, value) => plain(value),
    })
}

fn kind_name(heading: &Heading) -> &'static str {
    use ColumnType as T;
    let binary = heading.character_set() == 63;
    match heading.column_type() {
        T::MYSQL_TYPE_TINY => "tinyint",
        T::MYSQL_TYPE_SHORT => "smallint",
        T::MYSQL_TYPE_INT24 => "mediumint",
        T::MYSQL_TYPE_LONG => "int",
        T::MYSQL_TYPE_LONGLONG => "bigint",
        T::MYSQL_TYPE_FLOAT => "float",
        T::MYSQL_TYPE_DOUBLE => "double",
        T::MYSQL_TYPE_DECIMAL | T::MYSQL_TYPE_NEWDECIMAL => "decimal",
        T::MYSQL_TYPE_DATE | T::MYSQL_TYPE_NEWDATE => "date",
        T::MYSQL_TYPE_TIME | T::MYSQL_TYPE_TIME2 => "time",
        T::MYSQL_TYPE_DATETIME | T::MYSQL_TYPE_DATETIME2 => "datetime",
        T::MYSQL_TYPE_TIMESTAMP | T::MYSQL_TYPE_TIMESTAMP2 => "timestamp",
        T::MYSQL_TYPE_YEAR => "year",
        T::MYSQL_TYPE_BIT => "bit",
        T::MYSQL_TYPE_JSON => "json",
        T::MYSQL_TYPE_ENUM => "enum",
        T::MYSQL_TYPE_SET => "set",
        T::MYSQL_TYPE_GEOMETRY => "geometry",
        T::MYSQL_TYPE_NULL => "null",
        _ if binary => "binary",
        _ => "text",
    }
}

/// Functions that do something even in a transaction that only reads.
const ACTS: [&str; 10] = [
    "get_lock",
    "release_lock",
    "release_all_locks",
    "nextval",
    "setval",
    "sys_exec",
    "sys_eval",
    "sys_set",
    "master_pos_wait",
    "source_pos_wait",
];

/// One query, if it is of a kind that only reads. The transaction it runs in
/// refuses writes too.
fn reads(sql: &str) -> Result<&str> {
    let sql = one_query(sql)?;
    let words = words(sql, true)?;
    let first = words.first().map_or("", |w| w.0.as_str());
    let good = ["select", "with", "show", "explain", "describe", "desc", "table", "values"];
    if !good.contains(&first) {
        return Err(Error::OnlyReads);
    }
    if let Some((name, _)) = words.iter().find(|(w, called)| *called && ACTS.contains(&w.as_str())) {
        return Err(Error::Acts(name.clone()));
    }
    let next = |a: &str, b: &str| words.windows(2).any(|w| w[0].0 == a && w[1].0 == b);
    if next("into", "outfile") || next("into", "dumpfile") {
        return Err(Error::Acts("writing to a file".into()));
    }
    if next("next", "value") {
        return Err(Error::Acts("next value for".into()));
    }
    Ok(sql)
}

fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

fn ssl_opts(ssl: &Ssl, must_check: bool, host: &str) -> Result<SslOpts> {
    // Reads the files too, and says what is wrong with them.
    ssl::config(ssl)?;
    // The driver takes the path as it is.
    let file = |path: &std::path::Path| expand(path);
    let mut opts = SslOpts::default()
        .with_danger_tls_hostname_override(Some(host.trim_matches(['[', ']']).to_owned()))
        .with_danger_accept_invalid_certs(!(ssl.check || must_check));
    if let Some(ca) = &ssl.ca {
        opts = opts.with_root_certs(vec![file(ca).into()]).with_disable_built_in_roots(true);
    }
    if let Some(cert) = &ssl.cert {
        let key = ssl.key.as_ref().unwrap_or(cert);
        opts = opts.with_client_identity(Some(ClientIdentity::new(file(cert).into(), file(key).into())));
    }
    Ok(opts)
}

/// A link, taken apart.
struct Link {
    user: Option<String>,
    password: Option<String>,
    host: String,
    port: u16,
    name: Option<String>,
    /// It insists on SSL, and on checking the certificate.
    ssl: bool,
    must_check: bool,
}

impl Link {
    /// Reads a link as other tools write it. Settings that only matter to
    /// another tool are left out.
    fn read(link: &str) -> Result<Self> {
        let bad = |why: &str| Error::BadLink(why.into());
        let (_, rest) = link.split_once("://").ok_or(Error::UnknownLink)?;
        // A password may hold a `?` or `/` too, so look behind it.
        let from = rest.rfind('@').map_or(0, |i| i + 1);
        let (place, options) = rest[from..].split_once('?').unwrap_or((&rest[from..], ""));
        let (address, name) = place.split_once('/').unwrap_or((place, ""));
        if address.contains(',') {
            return Err(bad("it must name exactly one server"));
        }
        let (host, port) = match address.rsplit_once(':') {
            Some((host, port)) if !port.ends_with(']') => {
                (host, port.parse().map_err(|_| bad("the port isn't a number"))?)
            }
            _ => (address, 3306),
        };
        let (user, password) = match from {
            0 => (None, None),
            n => match rest[..n - 1].split_once(':') {
                Some((user, password)) => (Some(decode(user)?), Some(decode(password)?)),
                None => (Some(decode(&rest[..n - 1])?), None),
            },
        };
        let name = decode(name)?;
        let host = decode(host)?;
        let mut link = Self {
            user: user.filter(|u| !u.is_empty()),
            password,
            host: if host.is_empty() { "localhost".into() } else { host },
            port,
            name: Some(name).filter(|n| !n.is_empty()),
            ssl: false,
            must_check: false,
        };
        for option in options.split('&') {
            let (name, value) = option.split_once('=').unwrap_or((option, ""));
            let name = name.to_lowercase().replace(['-', '_'], "");
            let value = decode(value)?.to_lowercase();
            let on = matches!(value.as_str(), "true" | "1" | "yes");
            match (name.as_str(), value.as_str()) {
                ("sslmode", "required" | "require") => link.ssl = true,
                ("sslmode", v) if v.starts_with("verify") => (link.ssl, link.must_check) = (true, true),
                ("sslmode", "" | "disabled" | "disable" | "preferred" | "prefer" | "no-verify") => {}
                ("sslmode", _) => return Err(bad("its ssl-mode is unknown")),
                ("ssl" | "tls" | "usessl" | "requiressl", _) if on => link.ssl = true,
                ("ssl", v) if v.starts_with('{') => {
                    link.ssl = true;
                    link.must_check =
                        link.must_check || v.replace(' ', "").contains("\"rejectunauthorized\":true");
                }
                ("verifyservercertificate", _) if on => (link.ssl, link.must_check) = (true, true),
                ("sslaccept", "strict") => (link.ssl, link.must_check) = (true, true),
                ("sslca" | "sslcert" | "sslkey" | "sslcrl" | "sslrootcert", _) => {
                    return Err(bad(
                        "choose certificate files under SSL in the advanced options, not in the link",
                    ));
                }
                ("socket" | "socketpath" | "unixsocket", _) => {
                    return Err(bad("it uses a socket file; use the host and port instead"));
                }
                _ => {}
            }
        }
        Ok(link)
    }
}

/// The one server a link names, for testing SSL on its own.
pub(crate) fn server(to: &Connection) -> Result<(String, u16)> {
    let link = Link::read(to.link.text())?;
    Ok((link.host, link.port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_links_from_other_tools() {
        let read = |options: &str| {
            let link = Link::read(&format!("mysql://u:p?x%2F@db.example/shop{options}")).unwrap();
            assert_eq!((link.name.as_deref(), link.password.as_deref()), (Some("shop"), Some("p?x/")));
            assert_eq!((link.host.as_str(), link.port), ("db.example", 3306));
            (link.ssl, link.must_check)
        };
        assert_eq!(read(""), (false, false));
        assert_eq!(read("?ssl-mode=VERIFY_IDENTITY"), (true, true));
        assert_eq!(read("?sslmode=required&charset=utf8mb4"), (true, false));
        assert_eq!(read("?ssl={\"rejectUnauthorized\":true}"), (true, true));
        assert_eq!(read("?useSSL=false&connection_limit=5"), (false, false));
        for bad in ["ssl-ca=/a.pem", "socket=/tmp/m.sock", "ssl-mode=nonsense"] {
            assert!(Link::read(&format!("mysql://db/shop?{bad}")).is_err(), "{bad}");
        }
        let link = Link::read("mariadb://me@[::1]:3307/a%20b").unwrap();
        assert_eq!((link.host.as_str(), link.port, link.name.as_deref()), ("[::1]", 3307, Some("a b")));
        assert_eq!((link.user.as_deref(), link.password), (Some("me"), None));
        assert!(Link::read("mysql://a,b/shop").is_err());
        assert!(Link::read("mysql://a").unwrap().name.is_none());
    }

    #[test]
    fn rounds_decimals_like_the_database() {
        let d = |t, digits, scale| decimal(t, digits, scale);
        for (text, digits, scale, shown) in [
            ("1", 10, 2, "1.00"),
            ("-1.005", 10, 2, "-1.01"),
            ("0.004", 10, 2, "0.00"),
            ("-0.004", 10, 2, "0.00"),
            ("9.995", 10, 2, "10.00"),
            ("007", 5, 0, "7"),
            ("1e3", 6, 1, "1000.0"),
            ("12.5e-1", 6, 2, "1.25"),
            (".5", 3, 1, "0.5"),
            ("0.5", 1, 1, "0.5"),
            ("99999999999999999999.99", 22, 2, "99999999999999999999.99"),
        ] {
            assert_eq!(d(text, digits, scale).as_deref(), Some(shown), "{text}");
        }
        for (text, digits, scale) in
            [("1000", 5, 2), ("abc", 5, 2), ("", 5, 2), ("1.2.3", 5, 2), ("1", 2, 2), ("999.995", 5, 2)]
        {
            assert_eq!(d(text, digits, scale), None, "{text}");
        }
    }

    #[test]
    fn reads_choices() {
        assert_eq!(choices("enum('a','it''s','x,y','')"), ["a", "it's", "x,y", ""]);
    }

    #[test]
    fn takes_only_queries_that_read() {
        for good in
            ["select 1;", "(select 1) union (select 2)", "show tables", "with a as (select 1) table a"]
        {
            assert!(reads(good).is_ok(), "{good}");
        }
        for bad in [
            "delete from a",
            "set @a = 1",
            "select 1 into outfile 'x'",
            "select get_lock('a', 1)",
            "do sleep(1)",
            "select /*!50000 1 */",
            "call p()",
            "",
        ] {
            assert!(reads(bad).is_err(), "{bad}");
        }
    }
}
