//! Pairbase's core: preview a change, apply exactly what was approved, undo it.
//!
//! The desktop app and the AI connection both go through this crate, so the
//! same safety rules hold for people and for AI tools.

mod alter;
mod browse;
mod connection;
mod dump;
mod error;
mod journal;
mod map;
mod model;
mod mongo;
mod mysql;
mod postgres;
mod rows;
mod sqlite;
mod ssh;
mod ssl;
mod words;

pub use alter::{Alter, Built, LinkTo, NewColumn, OnDelete, Step};
pub use browse::{Cell, Count, Field, Look, Page, PageRow, Sort, TableInfo, Target};
pub use connection::{Connection, Place, Secret, SignIn, Ssh, Ssl, with_database};
pub use dump::{About, ColumnInfo, Dumped, IndexInfo, Link};
pub use error::{Error, Result, Tried, Why};
pub use journal::{Entry, Journal, State, new_key};
pub use map::{Map, MapColumn, MapLink, MapTable};
pub use model::*;

use mongo::Mongo;
use mysql::Mysql;
use postgres::Postgres;
use sqlite::Sqlite;
use ssl::Greeting;

/// An open database.
pub struct Database(Kind);

enum Kind {
    Postgres(Box<Postgres>),
    Mysql(Box<Mysql>),
    Sqlite(Box<Sqlite>),
    Mongo(Box<Mongo>),
}

/// Stops what a connection is doing, from outside. See [`Database::stopper`].
pub struct Stopper(Stop);

enum Stop {
    Postgres(Box<postgres::Stopper>),
    Mysql(Box<mysql::Stopper>),
    Sqlite(sqlite::Stopper),
}

impl Stopper {
    pub async fn stop(self) -> Result<()> {
        match self.0 {
            Stop::Postgres(s) => s.stop().await,
            Stop::Mysql(s) => s.stop().await,
            Stop::Sqlite(s) => {
                s.stop();
                Ok(())
            }
        }
    }
}

impl Database {
    /// Connects to a database on this computer, using a link such as `postgres://…`.
    pub async fn connect(url: &str) -> Result<Self> {
        Self::open(&Connection { link: url.into(), password: None, place: Place::Local }).await
    }

    /// Connects to a database on this computer, online, or behind an SSH server.
    ///
    /// Fails with `Error::UnknownSshServer` the first time an SSH server is
    /// seen. Show its fingerprint, and if the person approves, add it to
    /// `Ssh::trust` and try again.
    pub async fn open(to: &Connection) -> Result<Self> {
        let scheme = to.link.text().split("://").next().unwrap_or_default();
        Ok(Self(match scheme {
            "postgres" | "postgresql" => Kind::Postgres(Box::new(Box::pin(Postgres::connect(to)).await?)),
            "mysql" | "mariadb" => Kind::Mysql(Box::new(Box::pin(Mysql::connect(to)).await?)),
            "sqlite" => Kind::Sqlite(Box::new(Sqlite::open(to).await?)),
            "mongodb" | "mongodb+srv" => Kind::Mongo(Box::new(Box::pin(Mongo::connect(to)).await?)),
            _ => return Err(Error::UnknownLink),
        }))
    }

    /// Like `open`, but the link doesn't have to name a database. Then it opens
    /// one that this user may read. Also returns the link to what it opened.
    pub async fn open_any(to: &Connection) -> Result<(Self, String)> {
        let link = to.link.text();
        // These are there from the start. None of them is likely to hold the person's own tables.
        let usual: &[&str] = match link.split("://").next().unwrap_or_default() {
            _ if connection::names_database(link) => &[],
            "postgres" | "postgresql" => &["postgres", "defaultdb"],
            "mysql" | "mariadb" => &["information_schema"],
            "mongodb" | "mongodb+srv" => &["admin"],
            _ => &[],
        };
        if usual.is_empty() {
            return Ok((Self::open(to).await?, link.to_owned()));
        }
        let mut refused = None;
        for name in usual {
            let first = to.to_database(name);
            let mut db = match Self::open(&first).await {
                Ok(db) => db,
                // Only this database is off limits. A wrong password isn't tried again.
                Err(e @ (Error::NoPermission(_) | Error::NoSuchDatabase(_))) => {
                    refused.get_or_insert(e);
                    continue;
                }
                Err(Error::Database(why)) if why.starts_with("database \"") => {
                    refused.get_or_insert(Error::Database(why));
                    continue;
                }
                Err(e) => return Err(e),
            };
            for own in db.databases().await?.iter().filter(|n| !usual.contains(&n.as_str())).take(1) {
                let own = to.to_database(own);
                if let Ok(db) = Self::open(&own).await {
                    return Ok((db, own.link.text().to_owned()));
                }
            }
            return Ok((db, first.link.text().to_owned()));
        }
        Err(refused.unwrap_or(Error::NoDatabaseName))
    }

    /// Tests only SSL: that the server can be reached, encrypts, and has the
    /// right certificate. Does not sign in and never sends the password, so a
    /// failure here is never about the user name or password.
    ///
    /// Behind SSH, it has to sign in to the SSH server first.
    pub async fn test_ssl(to: &Connection) -> Result<()> {
        let scheme = to.link.text().split("://").next().unwrap_or_default();
        let (servers, greeting) = match scheme {
            "postgres" | "postgresql" => (vec![postgres::server(to)?], Greeting::Postgres),
            "mysql" | "mariadb" => (vec![mysql::server(to)?], Greeting::Mysql),
            "sqlite" => return Err(Error::SslOff),
            "mongodb" | "mongodb+srv" => (mongo::servers(to).await?, Greeting::Straight),
            _ => return Err(Error::UnknownLink),
        };
        ssl::test(&to.place, &servers, greeting).await
    }

    /// Tests only SSH: that the server is the right one and lets us in, passing
    /// through the jump server if there is one. The database is not contacted.
    pub async fn test_ssh(server: &Ssh) -> Result<()> {
        ssh::Tunnel::open(server).await.map(drop)
    }

    /// Where this connection points, without the user name or password.
    pub fn source(&self) -> &str {
        match &self.0 {
            Kind::Postgres(db) => &db.source,
            Kind::Mysql(db) => &db.source,
            Kind::Sqlite(db) => &db.source,
            Kind::Mongo(db) => &db.source,
        }
    }

    /// Whether the connection was lost and has to be opened again. MongoDB's
    /// driver reconnects by itself.
    pub fn is_closed(&self) -> bool {
        match &self.0 {
            Kind::Postgres(db) => db.is_closed(),
            Kind::Mysql(db) => db.is_closed(),
            Kind::Sqlite(db) => db.is_closed(),
            Kind::Mongo(_) => false,
        }
    }

    /// Asks the server for a sign of life. MongoDB's driver does that by itself.
    pub async fn answers(&mut self) -> bool {
        match &mut self.0 {
            Kind::Postgres(db) => db.answers().await,
            Kind::Mysql(db) => db.answers().await,
            Kind::Sqlite(db) => !db.is_closed(),
            Kind::Mongo(_) => true,
        }
    }

    /// A way to stop whatever this connection is doing, usable while it is
    /// busy. `None` if it is enough to drop the call.
    pub fn stopper(&self) -> Option<Stopper> {
        match &self.0 {
            Kind::Postgres(db) => Some(Stopper(Stop::Postgres(Box::new(db.stopper())))),
            Kind::Mysql(db) => Some(Stopper(Stop::Mysql(Box::new(db.stopper())))),
            Kind::Sqlite(db) => Some(Stopper(Stop::Sqlite(db.stopper()))),
            Kind::Mongo(_) => None,
        }
    }

    /// The databases on this server that this user may open, without the server's own.
    pub async fn databases(&mut self) -> Result<Vec<String>> {
        match &mut self.0 {
            Kind::Postgres(db) => db.databases().await,
            Kind::Mysql(db) => db.databases().await,
            Kind::Sqlite(_) => {
                Err(Error::Unsupported("a list of databases".into(), "a SQLite file holds only one".into()))
            }
            Kind::Mongo(db) => db.databases().await,
        }
    }

    /// Every table, view or collection this user may read.
    pub async fn tables(&mut self) -> Result<Vec<TableInfo>> {
        match &mut self.0 {
            Kind::Postgres(db) => db.tables().await,
            Kind::Mysql(db) => db.tables().await,
            Kind::Sqlite(db) => db.tables().await,
            Kind::Mongo(db) => db.tables().await,
        }
    }

    /// Reads one page of a table.
    pub async fn browse(&mut self, look: &Look) -> Result<Page> {
        look.check()?;
        match &mut self.0 {
            Kind::Postgres(db) => db.browse(look).await,
            Kind::Mysql(db) => db.browse(look).await,
            Kind::Sqlite(db) => db.browse(look).await,
            Kind::Mongo(db) => db.browse(look).await,
        }
    }

    /// Counts what `browse` would find on all pages together.
    pub async fn count(&mut self, look: &Look) -> Result<Count> {
        look.check()?;
        match &mut self.0 {
            Kind::Postgres(db) => db.count(look).await,
            Kind::Mysql(db) => db.count(look).await,
            Kind::Sqlite(db) => db.count(look).await,
            Kind::Mongo(db) => db.count(look).await,
        }
    }

    /// Runs one SQL query that only reads. The database itself refuses writes.
    ///
    /// With `full`, whole values and up to `MAX_ROWS` rows.
    pub async fn query(&mut self, sql: &str, full: bool) -> Result<Page> {
        match &mut self.0 {
            Kind::Postgres(db) => db.query(sql, full).await,
            Kind::Mysql(db) => db.query(sql, full).await,
            Kind::Sqlite(db) => db.query(sql, full).await,
            Kind::Mongo(_) => Err(Error::Unsupported("SQL".into(), "MongoDB doesn't use it".into())),
        }
    }

    /// The desktop editor asks for confirmation for changes. All other input
    /// stays on the existing read-only path. The driver enforces one statement.
    pub fn editor_change(&self, sql: &str) -> Result<Option<String>> {
        let tokens = words::words(words::one_query(sql)?, matches!(self.0, Kind::Mysql(_)))?;
        let Some((verb, _)) = tokens.first() else { return Ok(None) };
        Ok(match verb.as_str() {
            "insert" | "update" | "delete" | "replace" | "merge" | "create" | "alter" | "drop"
            | "truncate" | "rename" => Some(verb.to_uppercase()),
            _ => None,
        })
    }

    /// Execute one explicitly confirmed desktop change. No journal or automatic retry.
    pub async fn execute_change(&mut self, sql: &str) -> Result<u64> {
        if self.editor_change(sql)?.is_none() {
            return Err(Error::BadChange("expected one data or schema change".into()));
        }
        let sql = words::one_query(sql)?;
        match &mut self.0 {
            Kind::Postgres(db) => db.execute_change(sql).await,
            Kind::Mysql(db) => db.execute_change(sql).await,
            Kind::Sqlite(db) => db.execute_change(sql).await,
            Kind::Mongo(_) => Err(Error::Unsupported("SQL".into(), "MongoDB doesn't use it".into())),
        }
    }

    /// Runs a query again for one whole value of its result, by position.
    pub async fn query_value(&mut self, sql: &str, row: usize, column: usize) -> Result<Option<String>> {
        match &mut self.0 {
            Kind::Postgres(db) => db.query_value(sql, row, column).await,
            Kind::Mysql(db) => db.query_value(sql, row, column).await,
            Kind::Sqlite(db) => db.query_value(sql, row, column).await,
            Kind::Mongo(_) => Err(Error::Unsupported("SQL".into(), "MongoDB doesn't use it".into())),
        }
    }

    /// Facts about a table, or about the whole database without one.
    pub async fn about(&mut self, table: Option<(Option<&str>, &str)>) -> Result<About> {
        let name = table.map(|(_, name)| name);
        match &mut self.0 {
            Kind::Postgres(db) => db.about(table.map(|(s, t)| (s.unwrap_or("public"), t))).await,
            Kind::Mysql(db) => db.about(name).await,
            Kind::Sqlite(db) => db.about(name).await,
            Kind::Mongo(db) => db.about(name).await,
        }
    }

    /// Every table and how they link.
    pub async fn map(&mut self) -> Result<Map> {
        match &mut self.0 {
            Kind::Postgres(db) => db.map().await,
            Kind::Mysql(db) => db.map().await,
            Kind::Sqlite(db) => db.map().await,
            Kind::Mongo(_) => {
                Err(Error::Unsupported("A diagram".into(), "MongoDB doesn't link collections".into()))
            }
        }
    }

    /// Writes a table, or the whole database without one, as SQL that makes it
    /// again. Everything is read as it was at one moment.
    pub async fn dump(
        &mut self,
        table: Option<(Option<&str>, &str)>,
        to: Box<dyn std::io::Write + Send>,
    ) -> Result<Dumped> {
        let (name, out) = (table.map(|(_, name)| name), dump::Out::new(Some(to)));
        match &mut self.0 {
            Kind::Postgres(db) => db.dump(table.map(|(s, t)| (s.unwrap_or("public"), t)), out).await,
            Kind::Mysql(db) => db.dump(name, out).await,
            Kind::Sqlite(db) => db.dump(name, out).await,
            Kind::Mongo(_) => Err(Error::Unsupported("a dump".into(), "MongoDB doesn't use SQL".into())),
        }
    }

    /// Makes a table, or changes how one is built. Without `approved` it only tells the SQL
    /// this takes. With that same SQL as `approved`, it runs.
    ///
    /// There is no undo for this, so a person has to see the SQL in between.
    pub async fn alter(
        &mut self,
        (schema, table): (Option<&str>, &str),
        change: &Alter,
        approved: Option<&[String]>,
    ) -> Result<Vec<String>> {
        let step = Step { schema: schema.map(Into::into), table: table.into(), change: change.clone() };
        Ok(self.alter_all(&[step], approved).await?.sql)
    }

    /// The same for several changes, in this order. Each is worked out from how
    /// the database is now, so they name what is there by its name of now.
    /// PostgreSQL and SQLite do all of them or none. MySQL and MariaDB can't
    /// take anything back, so there it tells how far it got.
    pub async fn alter_all(&mut self, steps: &[Step], approved: Option<&[String]>) -> Result<Built> {
        if steps.is_empty() {
            return Err(Error::BadChange("there is nothing to change".into()));
        }
        for (i, step) in steps.iter().enumerate() {
            step.change.check(&step.table)?;
            if matches!(step.change, Alter::CreateTable { .. }) && alter::made_before(steps, i) {
                return Err(alter::taken(&step.table));
            }
        }
        match &mut self.0 {
            Kind::Postgres(db) => db.alter(steps, approved).await,
            Kind::Mysql(db) => db.alter(steps, approved).await,
            Kind::Sqlite(db) => db.alter(steps, approved).await,
            Kind::Mongo(_) => {
                Err(Error::Unsupported("the structure".into(), "MongoDB doesn't keep one".into()))
            }
        }
    }

    /// Works out what a change would do. Never writes to the database.
    pub async fn preview(&mut self, change: Change) -> Result<Preview> {
        change.check()?;
        let rows = match &mut self.0 {
            Kind::Postgres(db) => db.preview(&change).await?,
            Kind::Mysql(db) => db.preview(&change).await?,
            Kind::Sqlite(db) => db.preview(&change).await?,
            Kind::Mongo(db) => db.preview(&change).await?,
        };
        if rows.is_empty() {
            return Err(Error::NothingToChange);
        }
        Ok(Preview { source: self.source().to_owned(), via: None, by: None, change, rows })
    }

    /// Applies the approved rows of a preview, all or nothing, and records how
    /// to undo them. Fails if any of those rows changed since the preview.
    pub async fn apply(
        &mut self,
        journal: &Journal,
        preview: &Preview,
        approved: &Approved,
    ) -> Result<Entry> {
        if preview.source != self.source() {
            return Err(Error::WrongDatabase);
        }
        let rows = approved.pick(&preview.rows)?;
        let mut entry = Entry::new(self.source(), preview.via.clone(), preview.change.clone(), rows);
        entry.by = preview.by.clone();
        match &mut self.0 {
            Kind::Postgres(db) => db.apply(journal, entry).await,
            Kind::Mysql(db) => db.apply(journal, entry).await,
            Kind::Sqlite(db) => db.apply(journal, entry).await,
            Kind::Mongo(db) => db.apply(journal, entry).await,
        }
    }

    /// Puts back what a change replaced, all or nothing. Fails, and changes
    /// nothing, if anyone edited those rows after the change.
    pub async fn undo(&mut self, journal: &Journal, id: uuid::Uuid) -> Result<Entry> {
        let entry = journal.get(id)?;
        if entry.source != self.source() {
            return Err(Error::WrongDatabase);
        }
        if entry.state == State::Undone {
            return Err(Error::AlreadyUndone);
        }
        match &mut self.0 {
            Kind::Postgres(db) => db.undo(journal, entry).await,
            Kind::Mysql(db) => db.undo(journal, entry).await,
            Kind::Sqlite(db) => db.undo(journal, entry).await,
            Kind::Mongo(db) => db.undo(journal, entry).await,
        }
    }
}
