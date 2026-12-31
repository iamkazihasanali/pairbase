//! Changing how a MySQL or MariaDB table is built.

use super::{Mysql, Session, quote, word};
use crate::alter::{Alter, mysql_column, new_column, same};
use crate::{Error, Result};
use mysql_async::prelude::Queryable;

impl Mysql {
    /// The SQL for a change, and with `approved` also runs it. Always a single
    /// statement, because MySQL can't take back the first of two.
    pub async fn alter(
        &mut self,
        table: &str,
        change: &Alter,
        approved: Option<&[String]>,
    ) -> Result<Vec<String>> {
        let mut session = self.start(approved.is_some(), 290).await?;
        let done = session.alter(table, change, approved).await;
        self.end(session, done).await
    }
}

impl Session {
    async fn alter(
        &mut self,
        table: &str,
        change: &Alter,
        approved: Option<&[String]>,
    ) -> Result<Vec<String>> {
        let kind = self
            .all(
                "SELECT TABLE_TYPE FROM information_schema.TABLES
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                vec![table.into()],
            )
            .await?;
        let kind = kind.first().ok_or_else(|| Error::NotFound(table.to_owned()))?;
        if word(&kind[0]) != "BASE TABLE" {
            return Err(Error::Unsupported(table.to_owned(), "it is not an ordinary table".into()));
        }
        let start = format!("ALTER TABLE {}", quote(table));
        let sql = match change {
            Alter::RenameTable { to } => format!("{start} RENAME TO {}", quote(to)),
            Alter::AddColumn { name, kind, required, default } => {
                format!(
                    "{start} ADD COLUMN {}",
                    new_column(&quote(name), kind, *required, default.as_deref())
                )
            }
            Alter::ChangeColumn { column, name, kind, required, default } => {
                let made = self.made_by(table, false).await?;
                let old = quote(column);
                let new = mysql_column(&made, &old, kind.as_deref(), *required, default.as_deref())
                    .ok_or_else(|| Error::NotFound(column.clone()))?;
                format!("{start} CHANGE COLUMN {old} {} {new}", quote(name.as_ref().unwrap_or(column)))
            }
            Alter::DropColumn { column } => format!("{start} DROP COLUMN {}", quote(column)),
            Alter::AddIndex { name, columns, unique } => {
                let columns: Vec<_> = columns.iter().map(|c| quote(c)).collect();
                let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
                format!("{start} ADD {kind} {} ({})", quote(name), columns.join(", "))
            }
            Alter::DropIndex { name } => format!("{start} DROP INDEX {}", quote(name)),
        };
        let sql = vec![sql];
        if let Some(approved) = approved {
            same(&sql, approved)?;
            self.conn.query_drop(&sql[0]).await.map_err(|e| match e {
                mysql_async::Error::Io(e) => Error::Unclear(e.to_string()),
                e => e.into(),
            })?;
        }
        Ok(sql)
    }
}
