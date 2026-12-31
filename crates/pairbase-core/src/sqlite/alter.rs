//! Changing how a SQLite table is built.

use super::{Session, Sqlite, quote};
use crate::alter::{Alter, new_column, same};
use crate::{Error, Result};

impl Sqlite {
    /// The SQL for a change, and with `approved` also runs it, all or nothing.
    pub async fn alter(
        &mut self,
        table: &str,
        change: &Alter,
        approved: Option<&[String]>,
    ) -> Result<Vec<String>> {
        let (table, change, approved) = (table.to_owned(), change.clone(), approved.map(<[String]>::to_vec));
        self.work(approved.is_some(), 290, move |s| s.alter(&table, &change, approved.as_deref())).await
    }
}

impl Session<'_> {
    fn alter(&self, table: &str, change: &Alter, approved: Option<&[String]>) -> Result<Vec<String>> {
        let kind: Option<String> = self
            .db
            .prepare("SELECT type FROM pragma_table_list WHERE schema = 'main' AND name = ?")?
            .query_map([table], |r| r.get(0))?
            .next()
            .transpose()?;
        if kind.ok_or_else(|| Error::NotFound(table.to_owned()))? != "table" {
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
            Alter::ChangeColumn { column, name: Some(name), kind: None, required: None, default: None } => {
                format!("{start} RENAME COLUMN {} TO {}", quote(column), quote(name))
            }
            Alter::ChangeColumn { column, .. } => {
                let why = "SQLite can only rename a column that is already there";
                return Err(Error::Unsupported(column.clone(), why.into()));
            }
            Alter::DropColumn { column } => format!("{start} DROP COLUMN {}", quote(column)),
            Alter::AddIndex { name, columns, unique } => {
                let columns: Vec<_> = columns.iter().map(|c| quote(c)).collect();
                let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
                format!("CREATE {kind} {} ON {} ({})", quote(name), quote(table), columns.join(", "))
            }
            Alter::DropIndex { name } => format!("DROP INDEX {}", quote(name)),
        };
        let sql = vec![sql];
        if let Some(approved) = approved {
            same(&sql, approved)?;
            self.db.execute_batch(&sql[0])?;
            self.db.execute_batch("COMMIT")?;
        }
        Ok(sql)
    }
}
