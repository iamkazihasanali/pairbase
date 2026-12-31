//! SQLite: a file on this computer, read and written by the library inside
//! Pairbase. There is no server.

mod alter;
mod details;
mod dump;
mod map;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::Metadata,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use rusqlite::{
    Connection as Handle, ErrorCode, InterruptHandle, OpenFlags, Statement, TransactionBehavior,
    config::DbConfig,
    functions::FunctionFlags,
    hooks::Action as Event,
    params_from_iter,
    types::{Value as Raw, ValueRef},
};
use serde_json::Value;

use crate::{
    Action, Cell, Change, Condition, Connection, Count, Entry, Error, Field, Filter, Image, Journal, Look,
    MAX_ROWS, Page, PageRow, Place, Result, RowChange, State, Stored, TableInfo, Target, Test,
    browse::{MAX_COUNT, MAX_RESULT, SHOWN},
    connection::{decode, encode, expand},
    error::file_trouble,
    model::{expect_unchanged, hex, text, unhex},
    rows,
    words::{one_query, words},
};

/// The most characters of one opened value.
const MAX_VALUE: usize = 1_000_000;

type Row = BTreeMap<String, Stored>;
/// What was written since this was last emptied: how, in which table, which row.
type Events = Arc<Mutex<Vec<(Event, String, i64)>>>;

pub(crate) struct Sqlite {
    conn: Arc<Mutex<Open>>,
    interrupt: Arc<InterruptHandle>,
    path: PathBuf,
    file: Metadata,
    pub source: String,
}

struct Open {
    handle: Handle,
    /// Empty, in memory. Shows how SQLite would keep a value.
    draft: Handle,
    events: Events,
}

/// Interrupts a query from outside.
pub(crate) struct Stopper(Arc<InterruptHandle>);

impl Stopper {
    pub fn stop(self) {
        self.0.interrupt();
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(ErrorCode::OperationInterrupted) => Self::Stopped,
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                Self::Database("another program is using this file right now; try again in a moment".into())
            }
            Some(ErrorCode::CannotOpen | ErrorCode::PermissionDenied) => {
                Self::NoPermission("this file can't be opened for writing".into())
            }
            Some(ErrorCode::ReadOnly) => Self::NoPermission("this file can only be read".into()),
            Some(ErrorCode::NotADatabase) => {
                Self::Database("this file isn't a SQLite database, or it is encrypted".into())
            }
            _ => match e {
                rusqlite::Error::MultipleStatement => {
                    Self::BadChange("only one query can run at a time".into())
                }
                rusqlite::Error::SqliteFailure(_, Some(message)) => Self::Database(message),
                rusqlite::Error::SqlInputError { msg, .. } => Self::Database(msg),
                e => Self::Database(e.to_string()),
            },
        }
    }
}

impl Sqlite {
    pub async fn open(to: &Connection) -> Result<Self> {
        if !matches!(to.place, Place::Local) {
            return Err(Error::BadLink("a SQLite file has to be on this computer".into()));
        }
        let link = to.link.text();
        let path = link.strip_prefix("sqlite://").ok_or(Error::UnknownLink)?;
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        if path.is_empty() {
            return Err(Error::NoDatabaseName);
        }
        let path = expand(decode(path)?.as_ref());
        let bad = |why: String| Error::BadFile(path.display().to_string(), why);
        if !path.is_absolute() {
            return Err(Error::BadLink("the path of the file has to be complete".into()));
        }
        let path = path.canonicalize().map_err(|e| bad(file_trouble(&e)))?;
        let file = path.metadata().map_err(|e| bad(file_trouble(&e)))?;
        if !file.is_file() {
            return Err(bad("it is not a file".into()));
        }
        let source = format!("sqlite://{}", encode(&path.display().to_string()));
        let at = path.clone();
        let (open, interrupt) = blocking(move || {
            // Without CREATE, a wrong path can't make a new, empty database.
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
            let mut handle = Handle::open_with_flags(&at, flags)?;
            handle.busy_timeout(Duration::from_secs(5))?;
            handle.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
            // The second line is the first that really reads the file.
            handle.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA foreign_keys = ON;")?;
            handle.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))?;
            handle.create_scalar_function(
                "pairbase_has",
                2,
                FunctionFlags::SQLITE_UTF8
                    | FunctionFlags::SQLITE_DETERMINISTIC
                    | FunctionFlags::SQLITE_DIRECTONLY,
                |c| {
                    let part = c.get_raw(1).as_str()?.to_lowercase();
                    Ok(shown(c.get_raw(0), usize::MAX).is_some_and(|t| t.to_lowercase().contains(&part)))
                },
            )?;
            let events = Events::default();
            let seen = events.clone();
            handle_events(&mut handle, seen)?;
            let interrupt = handle.get_interrupt_handle();
            Ok((Open { handle, draft: Handle::open_in_memory()?, events }, interrupt))
        })
        .await?;
        Ok(Self { conn: Arc::new(Mutex::new(open)), interrupt: Arc::new(interrupt), path, file, source })
    }

    /// Whether the file is gone, or another one is in its place.
    pub fn is_closed(&self) -> bool {
        let Ok(now) = self.path.metadata() else { return true };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            (now.dev(), now.ino()) != (self.file.dev(), self.file.ino())
        }
        #[cfg(not(unix))]
        {
            now.created().ok() != self.file.created().ok()
        }
    }

    pub fn stopper(&self) -> Stopper {
        Stopper(self.interrupt.clone())
    }

    /// Works in a transaction on a thread of its own, since SQLite makes its
    /// caller wait. Only what the work itself commits is kept.
    async fn work<T: Send + 'static>(
        &self,
        writes: bool,
        seconds: u64,
        work: impl FnOnce(&Session) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        if self.is_closed() {
            return Err(Error::BadFile(self.path.display().to_string(), "it was moved or replaced".into()));
        }
        let conn = self.conn.clone();
        blocking(move || {
            let mut open = conn.lock().unwrap_or_else(PoisonError::into_inner);
            let Open { handle, draft, events } = &mut *open;
            let end = Instant::now() + Duration::from_secs(seconds);
            handle.progress_handler(10_000, Some(move || Instant::now() > end))?;
            handle.pragma_update(None, "query_only", !writes)?;
            let how = if writes { TransactionBehavior::Immediate } else { TransactionBehavior::Deferred };
            // Rolled back when it is dropped, unless it was committed.
            let tx = handle.transaction_with_behavior(how)?;
            work(&Session { db: &tx, draft, events })
        })
        .await
    }

    pub async fn tables(&mut self) -> Result<Vec<TableInfo>> {
        self.work(false, 20, |s| {
            let mut all = s.db.prepare(
                "SELECT name, type FROM pragma_table_list
                 WHERE schema = 'main' AND type IN ('table', 'view', 'virtual') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                 ORDER BY name",
            )?;
            let all = all.query_map([], |r| {
                Ok(TableInfo {
                    schema: None,
                    name: r.get(0)?,
                    view: r.get::<_, String>(1)? == "view",
                    about: None,
                })
            })?;
            Ok(all.collect::<Result<_, _>>()?)
        })
        .await
    }

    pub async fn browse(&mut self, look: &Look) -> Result<Page> {
        let look = look.clone();
        self.work(false, 20, move |s| s.browse(&look)).await
    }

    pub async fn count(&mut self, look: &Look) -> Result<Count> {
        let look = look.clone();
        self.work(false, 5, move |s| {
            let (table, _) = s.table(look.schema.as_deref(), &look.table)?;
            let mut values = vec![];
            let from = table.matching(&look, &mut values)?;
            let sql = format!("SELECT count(*) FROM (SELECT 1 FROM {from} LIMIT {})", MAX_COUNT + 1);
            Ok(Count::new(s.db.query_row(&sql, params_from_iter(&values), |r| r.get(0))?))
        })
        .await
    }

    pub async fn execute_change(&mut self, sql: &str) -> Result<u64> {
        use rusqlite::fallible_iterator::FallibleIterator;
        let sql = sql.to_owned();
        self.work(true, 290, move |s| {
            let mut statements = rusqlite::Batch::new(s.db, &sql);
            let mut statement = statements.next()?.ok_or_else(|| Error::BadChange("no SQL given".into()))?;
            if statements.next()?.is_some() {
                return Err(Error::BadChange("run one statement at a time".into()));
            }
            if statement.column_count() != 0 {
                return Err(Error::BadChange("remove RETURNING and run a separate SELECT".into()));
            }
            let count = statement.execute([])?;
            s.db.execute_batch("COMMIT")?;
            Ok(count as u64)
        })
        .await
    }

    pub async fn query(&mut self, sql: &str, full: bool) -> Result<Page> {
        let sql = reads(sql)?.to_owned();
        self.work(false, 30, move |s| {
            let mut query = s.reading(&sql)?;
            let columns = query.column_count();
            let fields = (0..columns)
                .map(|i| Field {
                    name: query.column_name(i).unwrap_or_default().into(),
                    kind: String::new(),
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
            let limit = if full { MAX_ROWS } else { MAX_RESULT };
            let mut found = query.query([])?;
            let mut rows = vec![];
            let mut more = false;
            while let Some(row) = found.next()? {
                if rows.len() == limit {
                    more = true;
                    break;
                }
                let cells = (0..columns).map(|i| Ok(cell(row.get_ref(i)?, full))).collect::<Result<_>>()?;
                rows.push(PageRow { key: vec![], cells });
            }
            Ok(Page { fields, rows, more, locked: Some("this is the result of a query".into()) })
        })
        .await
    }

    pub async fn query_value(&mut self, sql: &str, row: usize, column: usize) -> Result<Option<String>> {
        let sql = reads(sql)?.to_owned();
        self.work(false, 30, move |s| {
            let mut query = s.reading(&sql)?;
            if column >= query.column_count() {
                return Err(Error::NotFound("this column".into()));
            }
            let mut found = query.query([])?;
            for _ in 0..row {
                found.next()?;
            }
            let row = found.next()?.ok_or_else(|| Error::NotFound("this row".into()))?;
            Ok(shown(row.get_ref(column)?, MAX_VALUE))
        })
        .await
    }

    pub async fn preview(&mut self, change: &Change) -> Result<Vec<RowChange>> {
        let change = change.clone();
        self.work(false, 60, move |s| s.preview(&change)).await
    }

    pub async fn apply(&mut self, journal: &Journal, entry: Entry) -> Result<Entry> {
        let journal = journal.clone();
        self.work(true, 60, move |s| s.apply(&journal, entry)).await
    }

    pub async fn undo(&mut self, journal: &Journal, entry: Entry) -> Result<Entry> {
        let journal = journal.clone();
        self.work(true, 60, move |s| s.undo(&journal, entry)).await
    }
}

fn handle_events(handle: &mut Handle, seen: Events) -> Result<()> {
    Ok(handle.update_hook(Some(move |event, _: &str, table: &str, row| {
        seen.lock().unwrap_or_else(PoisonError::into_inner).push((event, table.to_owned(), row));
    }))?)
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| Error::Database(e.to_string()))?
}

/// The open file during one transaction.
struct Session<'a> {
    db: &'a rusqlite::Transaction<'a>,
    draft: &'a Handle,
    events: &'a Events,
}

#[derive(Clone, Copy, PartialEq)]
enum Written {
    Inserted,
    Updated,
    Deleted,
}

impl Session<'_> {
    fn reading(&self, sql: &str) -> Result<Statement<'_>> {
        let query = self.db.prepare(sql)?;
        if query.readonly() && query.column_count() > 0 { Ok(query) } else { Err(Error::OnlyReads) }
    }

    fn browse(&self, look: &Look) -> Result<Page> {
        let (table, locked) = self.table(look.schema.as_deref(), &look.table)?;
        let mut values = vec![];
        let from = table.matching(look, &mut values)?;
        let mut order = vec![];
        for sort in &look.sort {
            table.column(&sort.field)?;
            order.push(format!("t.{}{}", quote(&sort.field), if sort.down { " DESC" } else { "" }));
        }
        // Without a full order, rows could show up on two pages or on none.
        order.extend(table.key.iter().map(|k| format!("t.{}", quote(k))));
        if table.key.is_empty() && table.rowid {
            order.push("t.rowid".into());
        }
        let order = if order.is_empty() { String::new() } else { format!("ORDER BY {}", order.join(", ")) };
        let limit = look.limit();
        let sql = format!(
            "SELECT {} FROM {from} {order} LIMIT {} OFFSET {}",
            table.reads(),
            limit + 1,
            look.offset
        );
        let keys: Vec<usize> =
            table.key.iter().filter_map(|k| table.columns.iter().position(|c| c.name == *k)).collect();
        let mut query = self.db.prepare(&sql)?;
        let mut found = query.query(params_from_iter(&values))?;
        let mut rows = vec![];
        let mut more = false;
        while let Some(row) = found.next()? {
            if rows.len() == limit {
                more = true;
                break;
            }
            let key: Vec<Option<String>> =
                keys.iter().map(|i| Ok(shown(row.get_ref(*i)?, usize::MAX))).collect::<Result<_>>()?;
            let cells = (0..table.columns.len())
                .map(|i| Ok(cell(row.get_ref(i)?, look.full)))
                .collect::<Result<_>>()?;
            // SQLite allows a key to be empty. Such a row can't be named.
            let key = key.into_iter().collect::<Option<_>>().unwrap_or_default();
            rows.push(PageRow { key, cells });
        }
        Ok(Page { fields: self.fields(&table)?, rows, more, locked: locked.map(|e| e.to_string()) })
    }

    fn preview(&self, change: &Change) -> Result<Vec<RowChange>> {
        let table = self.load(change)?;
        match &change.action {
            Action::Update { filter, set } => {
                table.can_set(set)?;
                let new = self.kept(&table, set)?;
                let mut out = vec![];
                for before in self.find(&table, filter)? {
                    out.extend(rows::edited(table.key_of(&before)?, before, new.clone()));
                }
                Ok(out)
            }
            Action::Delete { filter } => self
                .find(&table, filter)?
                .into_iter()
                .map(|row| {
                    Ok(RowChange { key: table.key_of(&row)?, before: Some(Image::Stored(row)), after: None })
                })
                .collect(),
            Action::Edit { rows } => {
                let mut out = vec![];
                for edit in rows {
                    table.can_set(&edit.set)?;
                    let Some((_, before)) = self.pick(&table, &edit.key)? else {
                        return Err(Error::Conflict(vec![edit.key.clone()]));
                    };
                    let new = self.kept(&table, &edit.set)?;
                    out.extend(rows::edited(edit.key.clone(), before, new));
                }
                Ok(out)
            }
            Action::Insert { rows } => rows
                .iter()
                .map(|row| {
                    let row = self.kept(&table, row)?;
                    for k in &table.key {
                        if row.get(k).is_none_or(|v| *v == Stored::Null) && !table.column(k)?.counts {
                            return Err(Error::BadChange(format!(
                                "a new row needs a value for its key, {k}"
                            )));
                        }
                    }
                    Ok(RowChange { key: vec![], before: None, after: Some(Image::Stored(row)) })
                })
                .collect(),
        }
    }

    fn apply(&self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let table = self.load(&entry.change)?;
        let (mut ids, now) = self.lock(&table, &entry.rows)?;
        expect_unchanged(entry.rows.iter().zip(&now).map(|(r, now)| (r, r.before.as_ref(), now.as_ref())))?;

        let approved: Vec<Row> = entry.rows.iter().filter_map(|r| rows::row(&r.after).cloned()).collect();
        let start = self.start();
        let written = match &entry.change.action {
            Action::Update { .. } | Action::Edit { .. } => {
                for (change, new) in entry.rows.iter().zip(&approved) {
                    let asked = entry.change.action.asked(&change.key);
                    self.update(&table, &change.key, new, &asked)?;
                }
                Written::Updated
            }
            Action::Delete { .. } => {
                self.delete(&table, &entry.rows)?;
                Written::Deleted
            }
            Action::Insert { .. } => {
                for (change, new) in entry.rows.iter_mut().zip(&approved) {
                    change.key = self.insert(&table, new)?;
                    ids.push(self.db.last_insert_rowid());
                }
                Written::Inserted
            }
        };
        self.only_changed(&table, start, written, &ids, entry.rows.len())?;

        // Read back what is really there: the undo record must be the truth.
        let (_, stored) = self.lock(&table, &entry.rows)?;
        rows::applied::<Stored>(&mut entry, stored)?;
        journal.save(&entry)?;
        self.commit(journal, &entry, None)?;
        journal.settle(&mut entry, State::Applied)?;
        Ok(entry)
    }

    fn undo(&self, journal: &Journal, mut entry: Entry) -> Result<Entry> {
        let previous = entry.clone();
        let table = self.load(&entry.change)?;
        let (mut ids, now) = self.lock(&table, &entry.rows)?;
        expect_unchanged(entry.rows.iter().zip(&now).map(|(r, now)| (r, r.after.as_ref(), now.as_ref())))?;

        let before: Vec<Row> = entry.rows.iter().filter_map(|r| rows::row(&r.before).cloned()).collect();
        let start = self.start();
        let written = match &entry.change.action {
            Action::Update { .. } | Action::Edit { .. } => {
                let changed = rows::changed::<Stored>(&entry);
                let changed: BTreeSet<&str> = table
                    .columns
                    .iter()
                    .filter(|c| !c.generated && changed.contains(c.name.as_str()))
                    .map(|c| c.name.as_str())
                    .collect();
                for (change, old) in entry.rows.iter().zip(&before) {
                    self.update(&table, &change.key, old, &changed)?;
                }
                Written::Updated
            }
            Action::Delete { .. } => {
                for row in &before {
                    let row = row.iter().filter(|(k, _)| table.column(k).is_ok_and(|c| !c.generated));
                    self.insert(&table, &row.map(|(k, v)| (k.clone(), v.clone())).collect())?;
                    ids.push(self.db.last_insert_rowid());
                }
                Written::Inserted
            }
            Action::Insert { .. } => {
                self.delete(&table, &entry.rows)?;
                Written::Deleted
            }
        };
        self.only_changed(&table, start, written, &ids, entry.rows.len())?;

        let (_, restored) = self.lock(&table, &entry.rows)?;
        rows::undone::<Stored>(&mut entry, &restored)?;
        entry.state = State::Undoing;
        journal.save(&entry)?;
        self.commit(journal, &entry, Some(&previous))?;
        journal.settle(&mut entry, State::Undone)?;
        Ok(entry)
    }

    /// Commits. If that didn't work, the record goes back to how it was.
    fn commit(&self, journal: &Journal, entry: &Entry, previous: Option<&Entry>) -> Result<()> {
        let Err(e) = self.db.execute_batch("COMMIT") else { return Ok(()) };
        match previous {
            Some(previous) => journal.save(previous)?,
            None => journal.discard(entry.id),
        }
        Err(e.into())
    }

    /// A table that can be changed safely.
    fn load(&self, change: &Change) -> Result<Table> {
        match self.table(change.schema.as_deref(), &change.table)? {
            (table, None) => Ok(table),
            (_, Some(why)) => Err(why),
        }
    }

    /// Any table or view, and why it can't be changed, if it can't.
    fn table(&self, schema: Option<&str>, name: &str) -> Result<(Table, Option<Error>)> {
        let missing = || Error::NotFound(name.to_owned());
        if schema.is_some_and(|s| !s.is_empty() && s != "main") {
            return Err(missing());
        }
        let found = self.db.query_row(
            "SELECT type, wr, strict FROM pragma_table_list WHERE schema = 'main' AND name = ?1",
            [name],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, bool>(2)?)),
        );
        let (kind, without_rowid, strict) = match found {
            Err(rusqlite::Error::QueryReturnedNoRows) => return Err(missing()),
            found => found?,
        };
        let mut key = vec![];
        let mut columns = vec![];
        let mut query = self.db.prepare(
            "SELECT name, type, \"notnull\", dflt_value IS NOT NULL, pk, hidden
             FROM pragma_table_xinfo(?1, 'main') WHERE hidden <> 1 ORDER BY cid",
        )?;
        let mut found = query.query([name])?;
        while let Some(r) = found.next()? {
            let column = Column {
                name: r.get(0)?,
                ty: r.get(1)?,
                can_be_empty: !r.get::<_, bool>(2)?,
                has_default: r.get(3)?,
                generated: r.get::<_, i64>(5)? > 1,
                counts: false,
            };
            let place: i64 = r.get(4)?;
            if place > 0 {
                key.push((place, column.name.clone()));
            }
            columns.push(column);
        }
        key.sort();
        let key: Vec<String> = key.into_iter().map(|(_, name)| name).collect();
        let rowid = kind == "table" && !without_rowid;
        if let [only] = &key[..]
            && rowid
            && let Some(column) = columns.iter_mut().find(|c| c.name == *only)
            && column.ty.eq_ignore_ascii_case("integer")
        {
            // Another name for the row's own number.
            column.counts = true;
            column.can_be_empty = false;
            column.has_default = true;
        }
        let why = if kind != "table" {
            Some("it is not an ordinary table")
        } else if key.is_empty() {
            Some("it has no primary key, so its rows can't be told apart")
        } else {
            None
        };
        let why = why.map(|why| Error::Unsupported(name.to_owned(), why.into()));
        let free = !columns.iter().any(|c| c.name.eq_ignore_ascii_case("rowid"));
        Ok((
            Table {
                name: format!("main.{}", quote(name)),
                label: name.to_owned(),
                columns,
                key,
                rowid: rowid && free,
                without_rowid,
                strict,
            },
            why,
        ))
    }

    /// What a person needs to know about each column.
    fn fields(&self, table: &Table) -> Result<Vec<Field>> {
        let mut query = self.db.prepare(
            "SELECT f.\"from\", f.\"table\",
                    coalesce(f.\"to\", (SELECT name FROM pragma_table_info(f.\"table\") WHERE pk = 1))
             FROM pragma_foreign_key_list(?1, 'main') f
             GROUP BY f.id HAVING count(*) = 1",
        )?;
        let mut targets: HashMap<String, Target> = HashMap::new();
        let mut found = query.query([&table.label])?;
        while let Some(r) = found.next()? {
            if let Some(field) = r.get::<_, Option<String>>(2)? {
                targets.insert(r.get(0)?, Target { schema: String::new(), table: r.get(1)?, field });
            }
        }
        Ok(table
            .columns
            .iter()
            .map(|c| Field {
                name: c.name.clone(),
                kind: c.ty.to_lowercase(),
                key: table.key.contains(&c.name),
                can_be_empty: c.can_be_empty,
                has_default: c.has_default,
                generated: c.generated,
                text: c.nature(table.strict) == Nature::Text,
                ordered: true,
                choices: vec![],
                points_to: targets.remove(&c.name),
            })
            .collect())
    }

    /// The given values the way SQLite will keep them. The column's type
    /// decides that, and only by SQLite's own rules.
    fn kept(&self, table: &Table, values: &BTreeMap<String, Value>) -> Result<Row> {
        let mut out = Row::new();
        for (name, value) in values {
            let column = table.column(name)?;
            if column.generated {
                return Err(Error::Unsupported(
                    format!("column {name}"),
                    "it is calculated by the database".into(),
                ));
            }
            let nature = column.nature(table.strict);
            let refuses = || {
                let short: String = text(value).unwrap_or_default().chars().take(60).collect();
                Error::BadChange(format!(
                    "“{short}” doesn't fit in the column {name}, which is {}",
                    column.ty
                ))
            };
            let raw = typed(value, nature, &column.ty);
            let strict = if table.strict { " STRICT" } else { "" };
            self.draft.execute_batch(&format!("CREATE TABLE d(v {}){strict}", nature.name(table.strict)))?;
            let done = self
                .draft
                .query_row("INSERT INTO d VALUES (?1) RETURNING v", [&raw], |r| Ok(stored(r.get_ref(0)?)));
            self.draft.execute_batch("DROP TABLE d")?;
            let kept = done.map_err(|_| refuses())??;
            // SQLite would keep "abc" in a column of numbers.
            if matches!(kept, Stored::Text(_)) && column.wants_number() {
                return Err(refuses());
            }
            out.insert(name.clone(), kept);
        }
        Ok(out)
    }

    fn find(&self, table: &Table, filter: &Filter) -> Result<Vec<Row>> {
        if let Filter::Keys(keys) = filter {
            let found = keys.iter().filter_map(|k| self.pick(table, k).transpose());
            return found.map(|r| r.map(|(_, row)| row)).collect();
        }
        let mut values = vec![];
        let tests = match filter {
            Filter::Where(conditions) => table.tests(conditions, &mut values)?.join(" AND "),
            _ => "1".into(),
        };
        let order: Vec<_> = table.key.iter().map(|k| format!("t.{}", quote(k))).collect();
        let sql = format!(
            "SELECT {} FROM {} t WHERE {tests} ORDER BY {} LIMIT {}",
            table.reads(),
            table.name,
            order.join(", "),
            MAX_ROWS + 1
        );
        let mut query = self.db.prepare(&sql)?;
        let mut found = query.query(params_from_iter(&values))?;
        let mut out = vec![];
        while let Some(row) = found.next()? {
            if out.len() == MAX_ROWS {
                return Err(Error::TooManyRows(MAX_ROWS));
            }
            out.push(table.row(row, 0)?);
        }
        Ok(out)
    }

    /// The row with this key, and its own number.
    fn pick(&self, table: &Table, key: &[String]) -> Result<Option<(i64, Row)>> {
        let mut values = vec![];
        let test = table.has_key(std::slice::from_ref(&key.to_vec()), &mut values)?;
        let id = if table.rowid { "t.rowid" } else { "0" };
        let sql = format!("SELECT {id}, {} FROM {} t WHERE {test} LIMIT 2", table.reads(), table.name);
        let mut query = self.db.prepare_cached(&sql)?;
        let mut found = query.query(params_from_iter(&values))?;
        let Some(row) = found.next()? else { return Ok(None) };
        let picked = (row.get(0)?, table.row(row, 1)?);
        // The number 5 and the text "5" can be two keys in the same column.
        if found.next()?.is_some() {
            return Err(Error::Unsupported(
                table.label.clone(),
                format!("two of its rows have a key that reads {}", key.join(", ")),
            ));
        }
        Ok(Some(picked))
    }

    /// Each row's number and current state, in the same order. Nobody else can
    /// write to the file until this transaction ends.
    #[allow(clippy::type_complexity)]
    fn lock(&self, table: &Table, rows: &[RowChange]) -> Result<(Vec<i64>, Vec<Option<Image>>)> {
        let mut ids = vec![];
        let mut out = vec![];
        for row in rows {
            let found = if row.key.is_empty() { None } else { self.pick(table, &row.key)? };
            out.push(found.map(|(id, row)| {
                ids.push(id);
                Image::Stored(row)
            }));
        }
        Ok((ids, out))
    }

    fn write(&self, sql: &str, values: &[Raw]) -> Result<()> {
        if self.db.prepare_cached(sql)?.execute(params_from_iter(values))? == 1 {
            Ok(())
        } else {
            Err(Error::ResultDiffers)
        }
    }

    fn update(&self, table: &Table, key: &[String], row: &Row, columns: &BTreeSet<&str>) -> Result<()> {
        let mut values = vec![];
        let mut set = vec![];
        for name in columns {
            values.push(raw(row.get(*name).unwrap_or(&Stored::Null))?);
            set.push(format!("{} = ?", quote(name)));
        }
        let test = table.has_key(std::slice::from_ref(&key.to_vec()), &mut values)?;
        // A conflict must fail, whatever the table's own rules say.
        self.write(
            &format!("UPDATE OR ABORT {} AS t SET {} WHERE {test}", table.name, set.join(", ")),
            &values,
        )
    }

    fn delete(&self, table: &Table, rows: &[RowChange]) -> Result<()> {
        for row in rows {
            let mut values = vec![];
            let test = table.has_key(std::slice::from_ref(&row.key), &mut values)?;
            self.write(&format!("DELETE FROM {} AS t WHERE {test}", table.name), &values)?;
        }
        Ok(())
    }

    /// Adds one new row and returns its key. Columns left out get their defaults.
    fn insert(&self, table: &Table, row: &Row) -> Result<Vec<String>> {
        let names: Vec<_> = row.keys().map(|k| quote(k)).collect();
        let what = if names.is_empty() {
            "DEFAULT VALUES".into()
        } else {
            format!("({}) VALUES ({})", names.join(", "), vec!["?"; names.len()].join(", "))
        };
        let key: Vec<_> = table.key.iter().map(|k| quote(k)).collect();
        let sql = format!("INSERT OR ABORT INTO {} {what} RETURNING {}", table.name, key.join(", "));
        let values: Vec<Raw> = row.values().map(raw).collect::<Result<_>>()?;
        let mut query = self.db.prepare_cached(&sql)?;
        let mut found = query.query(params_from_iter(&values))?;
        // A trigger may skip the row, in which case nothing comes back.
        let added = found.next()?.ok_or(Error::ResultDiffers)?;
        let key = (0..table.key.len())
            .map(|i| shown(added.get_ref(i)?, usize::MAX).ok_or(Error::ResultDiffers))
            .collect::<Result<_>>()?;
        found.next()?;
        Ok(key)
    }

    fn start(&self) -> u64 {
        self.events.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.db.total_changes()
    }

    /// Refuses if anything other than the expected rows was written, for
    /// example by a trigger or a cascading delete. A trigger that only touches
    /// the same rows is fine: what it did is read back and recorded.
    fn only_changed(
        &self,
        table: &Table,
        start: u64,
        written: Written,
        ids: &[i64],
        rows: usize,
    ) -> Result<()> {
        let all = (self.db.total_changes() - start) as usize;
        let events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
        let ids: BTreeSet<i64> = ids.iter().copied().collect();
        let mut others = BTreeSet::new();
        for (event, name, id) in events.iter() {
            let fine = matches!(
                (event, written),
                (Event::SQLITE_INSERT, Written::Inserted)
                    | (Event::SQLITE_DELETE, Written::Deleted)
                    | (Event::SQLITE_UPDATE, Written::Inserted | Written::Updated)
            );
            if *name != table.label {
                others.insert(name.clone());
            } else if !fine || !ids.contains(id) {
                others.insert(format!("other rows of {name}"));
            }
        }
        // SQLite counts these, but doesn't say where they are.
        let silent = if table.without_rowid { rows } else { 0 };
        if others.is_empty() && all != events.len() + silent {
            others.insert("other rows".into());
        }
        if others.is_empty() {
            Ok(())
        } else {
            Err(Error::SideEffects(others.into_iter().collect::<Vec<_>>().join(", ")))
        }
    }
}

struct Table {
    /// Quoted and ready for SQL.
    name: String,
    label: String,
    columns: Vec<Column>,
    key: Vec<String>,
    /// Its rows have a number that can be asked for.
    rowid: bool,
    without_rowid: bool,
    strict: bool,
}

struct Column {
    name: String,
    /// As it was declared. Can be anything, even empty.
    ty: String,
    can_be_empty: bool,
    has_default: bool,
    generated: bool,
    /// `INTEGER PRIMARY KEY`, which counts up by itself.
    counts: bool,
}

/// What a column turns its values into, if it can. SQLite calls it affinity.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Nature {
    Integer,
    Real,
    Numeric,
    Text,
    /// Keeps everything as it comes.
    Any,
}

impl Nature {
    fn name(self, strict: bool) -> &'static str {
        match self {
            Self::Integer => "INTEGER",
            Self::Real => "REAL",
            Self::Numeric => "NUMERIC",
            Self::Text => "TEXT",
            Self::Any if strict => "ANY",
            Self::Any => "BLOB",
        }
    }
}

impl Column {
    /// SQLite's own rules, in its order.
    fn nature(&self, strict: bool) -> Nature {
        let ty = self.ty.to_uppercase();
        let has = |parts: &[&str]| parts.iter().any(|p| ty.contains(p));
        if has(&["INT"]) {
            Nature::Integer
        } else if has(&["CHAR", "CLOB", "TEXT"]) {
            Nature::Text
        } else if ty.is_empty() || has(&["BLOB"]) || strict && ty == "ANY" {
            Nature::Any
        } else if has(&["REAL", "FLOA", "DOUB"]) {
            Nature::Real
        } else {
            Nature::Numeric
        }
    }

    fn wants_number(&self) -> bool {
        let ty = self.ty.to_uppercase();
        ["INT", "REAL", "FLOA", "DOUB", "NUMERIC", "DECIMAL", "BOOL"].iter().any(|p| ty.contains(p))
    }
}

impl Table {
    fn column(&self, name: &str) -> Result<&Column> {
        self.columns.iter().find(|c| c.name == name).ok_or_else(|| Error::NotFound(format!("column {name}")))
    }

    fn reads(&self) -> String {
        self.columns.iter().map(|c| format!("t.{}", quote(&c.name))).collect::<Vec<_>>().join(", ")
    }

    fn row(&self, row: &rusqlite::Row<'_>, first: usize) -> Result<Row> {
        self.columns
            .iter()
            .enumerate()
            .map(|(i, c)| Ok((c.name.clone(), stored(row.get_ref(first + i)?)?)))
            .collect()
    }

    fn key_of(&self, row: &Row) -> Result<Vec<String>> {
        let key = self.key.iter().map(|k| row.get(k).and_then(Stored::text)).collect::<Option<_>>();
        key.ok_or_else(|| {
            Error::Unsupported(self.label.clone(), "one of these rows has nothing in its key".into())
        })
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

    /// `table t WHERE …` for what someone is looking at.
    fn matching(&self, look: &Look, values: &mut Vec<Raw>) -> Result<String> {
        let mut all = vec![];
        let tests = self.tests(&look.conditions, values)?;
        if !tests.is_empty() {
            all.push(format!("({})", tests.join(if look.any { " OR " } else { " AND " })));
        }
        let search = look.search.trim();
        if !search.is_empty() && !self.columns.is_empty() {
            let any: Vec<_> = self.columns.iter().map(|c| has_text(&c.name)).collect();
            values.extend(any.iter().map(|_| Raw::Text(search.into())));
            all.push(format!("({})", any.join(" OR ")));
        }
        if let Some(keys) = &look.keys {
            all.push(self.has_key(keys, values)?);
        }
        Ok(format!("{} t WHERE {}", self.name, if all.is_empty() { "1".into() } else { all.join(" AND ") }))
    }

    /// One test per condition, with `t` as the table.
    fn tests(&self, conditions: &[Condition], values: &mut Vec<Raw>) -> Result<Vec<String>> {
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
                    values.push(Raw::Text(part.clone()));
                    tests.push(has_text(&c.field));
                    continue;
                }
                Test::Equal(v) => ("=", v),
                // Rows without a value also differ from it.
                Test::NotEqual(v) => ("IS NOT", v),
                Test::Less(v) => ("<", v),
                Test::LessOrEqual(v) => ("<=", v),
                Test::Greater(v) => (">", v),
                Test::GreaterOrEqual(v) => (">=", v),
            };
            if value.is_null() {
                return Err(Error::BadChange("use “empty” to look for missing values".into()));
            }
            let nature = column.nature(self.strict);
            let mut value = typed(value, nature, &column.ty);
            // A column without a type may hold numbers. What a person types is
            // always text.
            if nature == Nature::Any
                && let Raw::Text(t) = &value
                && let Some(number) = number(t)
            {
                if op == "=" || op == "IS NOT" {
                    let not = if op == "=" { "" } else { "NOT " };
                    tests.push(format!("{not}coalesce({field} IN (?, ?), 0)"));
                    values.extend([value, number]);
                    continue;
                }
                value = number;
            }
            values.push(value);
            tests.push(format!("{field} {op} ?"));
        }
        Ok(tests)
    }

    /// Tests for one of these keys. A key is only text here, while SQLite may
    /// hold a number or bytes, so everything that reads the same is tried.
    fn has_key(&self, keys: &[Vec<String>], values: &mut Vec<Raw>) -> Result<String> {
        if self.key.is_empty() || keys.iter().any(|k| k.len() != self.key.len()) {
            return Err(Error::BadChange("a row was named without its whole key".into()));
        }
        if keys.is_empty() {
            return Ok("0".into());
        }
        let names: Vec<_> = self.key.iter().map(|k| format!("t.{}", quote(k))).collect();
        let natures: Vec<_> =
            self.key.iter().map(|k| Ok(self.column(k)?.nature(self.strict))).collect::<Result<_>>()?;
        if let ([name], [nature]) = (&names[..], &natures[..]) {
            let start = values.len();
            keys.iter().for_each(|k| values.extend(readings(&k[0], *nature)));
            return Ok(format!("{name} IN ({})", vec!["?"; values.len() - start].join(", ")));
        }
        let any: Vec<_> = keys
            .iter()
            .map(|key| {
                let parts: Vec<_> = names
                    .iter()
                    .zip(&natures)
                    .zip(key)
                    .map(|((name, nature), part)| {
                        let readings = readings(part, *nature);
                        let marks = vec!["?"; readings.len()].join(", ");
                        values.extend(readings);
                        format!("{name} IN ({marks})")
                    })
                    .collect();
                format!("({})", parts.join(" AND "))
            })
            .collect();
        // Brackets in pairs, since SQLite allows only so many ORs in a row.
        Ok(either(&any))
    }
}

fn either(all: &[String]) -> String {
    match all {
        [] => "0".into(),
        [one] => one.clone(),
        all => {
            let (a, b) = all.split_at(all.len() / 2);
            format!("({} OR {})", either(a), either(b))
        }
    }
}

/// Every value that `Stored::text` would write like this.
fn readings(text: &str, nature: Nature) -> Vec<Raw> {
    let mut all = vec![Raw::Text(text.into())];
    all.extend(unhex(text).map(Raw::Blob));
    // Other columns turn the text into a number by themselves.
    if nature == Nature::Any {
        all.extend(number(text));
    }
    all
}

fn number(text: &str) -> Option<Raw> {
    let text = text.trim();
    if !text.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) {
        return None;
    }
    text.parse().map(Raw::Integer).or_else(|_| text.parse().map(Raw::Real)).ok()
}

/// What someone typed, before the column does its part.
fn typed(value: &Value, nature: Nature, ty: &str) -> Raw {
    match value {
        Value::Null => Raw::Null,
        Value::Bool(b) => Raw::Integer((*b).into()),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(n), _) => Raw::Integer(n),
            (None, Some(n)) if n.is_finite() => Raw::Real(n),
            _ => Raw::Text(n.to_string()),
        },
        Value::String(s) => {
            let bool = ty.to_uppercase().contains("BOOL");
            match s.as_str() {
                "true" if bool => Raw::Integer(1),
                "false" if bool => Raw::Integer(0),
                s if nature == Nature::Any => unhex(s).map_or_else(|| Raw::Text(s.into()), Raw::Blob),
                s => Raw::Text(s.into()),
            }
        }
        other => Raw::Text(other.to_string()),
    }
}

fn stored(value: ValueRef<'_>) -> Result<Stored> {
    Ok(match value {
        ValueRef::Null => Stored::Null,
        ValueRef::Integer(n) => Stored::Int(n),
        ValueRef::Real(n) => Stored::Real(format!("{n:?}")),
        ValueRef::Text(t) => Stored::Text(
            std::str::from_utf8(t)
                .map_err(|_| {
                    Error::Unsupported("this row".into(), "it has text in it that isn't valid Unicode".into())
                })?
                .into(),
        ),
        ValueRef::Blob(b) => Stored::Blob(hex(b)),
    })
}

fn raw(value: &Stored) -> Result<Raw> {
    let broken = || Error::BadChange("a stored value is damaged".into());
    Ok(match value {
        Stored::Null => Raw::Null,
        Stored::Int(n) => Raw::Integer(*n),
        Stored::Real(t) => Raw::Real(t.parse().map_err(|_| broken())?),
        Stored::Text(t) => Raw::Text(t.clone()),
        Stored::Blob(h) => Raw::Blob(unhex(&format!("0x{h}")).ok_or_else(broken)?),
    })
}

/// At most this many characters, as a person sees them.
fn shown(value: ValueRef<'_>, most: usize) -> Option<String> {
    Some(match value {
        ValueRef::Null => return None,
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(n) => format!("{n:?}"),
        ValueRef::Text(t) => {
            // A character has at most four bytes.
            let start = &t[..t.len().min(most.saturating_mul(4))];
            String::from_utf8_lossy(start).chars().take(most).collect()
        }
        ValueRef::Blob(b) => format!("0x{}", hex(&b[..b.len().min(most)])).chars().take(most).collect(),
    })
}

fn cell(value: ValueRef<'_>, full: bool) -> Cell {
    Cell::new(shown(value, if full { usize::MAX } else { SHOWN + 1 }), false, full)
}

/// `LIKE` would give `%` and `_` a special meaning, and only knows plain ASCII.
fn has_text(column: &str) -> String {
    format!("pairbase_has(t.{}, ?)", quote(column))
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// One query, if it is of a kind that only reads. `PRAGMA` and `ATTACH` are
/// left out: they can change settings or open other files.
fn reads(sql: &str) -> Result<&str> {
    let sql = one_query(sql)?;
    match words(sql, false)?.first().map_or("", |w| w.0.as_str()) {
        "select" | "with" | "values" | "explain" => Ok(sql),
        _ => Err(Error::OnlyReads),
    }
}
