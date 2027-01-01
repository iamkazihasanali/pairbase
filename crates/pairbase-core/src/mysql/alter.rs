//! Changing how a MySQL or MariaDB table is built.

use super::{Mysql, Session, quote, word};
use crate::alter::{
    Alter, Built, LinkTo, Step, create_table, is_key, list, made_before, mysql_column, new_column, same,
    taken,
};
use crate::{Error, Result};
use mysql_async::prelude::Queryable;

impl Mysql {
    /// The SQL for these changes, and with `approved` also runs it. Always a
    /// single statement for each, because MySQL can't take back the first of two.
    pub async fn alter(&mut self, steps: &[Step], approved: Option<&[String]>) -> Result<Built> {
        let mut session = self.start(approved.is_some(), 290).await?;
        let done = session.alter(steps, approved).await;
        self.end(session, done).await
    }
}

impl Session {
    async fn alter(&mut self, steps: &[Step], approved: Option<&[String]>) -> Result<Built> {
        let mut sql = vec![];
        for (i, step) in steps.iter().enumerate() {
            sql.push(self.plan(&step.table, &step.change, made_before(steps, i)).await?);
        }
        let (mut done, mut why) = (0, None);
        if let Some(approved) = approved {
            same(&sql, approved)?;
            for one in &sql {
                match self.conn.query_drop(one).await {
                    Ok(()) => done += 1,
                    Err(mysql_async::Error::Io(e)) => return Err(Error::Unclear(e.to_string())),
                    Err(e) if done == 0 => return Err(e.into()),
                    Err(e) => {
                        why = Some(Error::from(e).to_string());
                        break;
                    }
                }
            }
        }
        Ok(Built { sql, done, why })
    }

    /// `made` is when an earlier change makes the table.
    async fn plan(&mut self, table: &str, change: &Alter, made: bool) -> Result<String> {
        let kind = self
            .all(
                "SELECT TABLE_TYPE FROM information_schema.TABLES
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                vec![table.into()],
            )
            .await?;
        let new = matches!(change, Alter::CreateTable { .. });
        match kind.first().map(|r| word(&r[0])).as_deref() {
            Some(_) if new => return Err(taken(table)),
            None if !new && !made => return Err(Error::NotFound(table.to_owned())),
            None | Some("BASE TABLE") => {}
            _ => return Err(Error::Unsupported(table.to_owned(), "it is not an ordinary table".into())),
        }
        let place = |to: &LinkTo| quote(&to.table);
        let start = format!("ALTER TABLE {}", quote(table));
        Ok(match change {
            Alter::RenameTable { to } => format!("{start} RENAME TO {}", quote(to)),
            Alter::CreateTable { columns } => {
                create_table(&quote(table), columns, " AUTO_INCREMENT", quote, place)
            }
            Alter::AddLink { columns, to } => {
                format!("{start} ADD FOREIGN KEY ({}) {}", list(columns, quote), to.sql(&place(to), quote))
            }
            Alter::AddColumn { name, kind, required, default, to } => {
                let column = new_column(&quote(name), kind, *required, default.as_deref());
                let link = to.as_ref().map_or(String::new(), |to| {
                    format!(", ADD FOREIGN KEY ({}) {}", quote(name), to.sql(&place(to), quote))
                });
                format!("{start} ADD COLUMN {column}{link}")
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
            Alter::DropIndex { name } if name.trim().eq_ignore_ascii_case("primary") => {
                return Err(is_key(table));
            }
            Alter::DropIndex { name } => format!("{start} DROP INDEX {}", quote(name)),
            Alter::DropLink { name } => format!("{start} DROP FOREIGN KEY {}", quote(name)),
        })
    }
}
