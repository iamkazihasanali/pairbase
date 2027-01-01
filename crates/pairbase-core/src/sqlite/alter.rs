//! Changing how a SQLite table is built.

use super::{Session, Sqlite, quote};
use crate::alter::{Alter, Built, LinkTo, Step, create_table, made_before, new_column, same, taken};
use crate::{Error, Result};

impl Sqlite {
    /// The SQL for these changes, and with `approved` also runs it, all or nothing.
    pub async fn alter(&mut self, steps: &[Step], approved: Option<&[String]>) -> Result<Built> {
        let (steps, approved) = (steps.to_vec(), approved.map(<[String]>::to_vec));
        self.work(approved.is_some(), 290, move |s| s.alter(&steps, approved.as_deref())).await
    }
}

impl Session<'_> {
    fn alter(&self, steps: &[Step], approved: Option<&[String]>) -> Result<Built> {
        let plan = |(i, s): (usize, &Step)| self.plan(&s.table, &s.change, made_before(steps, i));
        let sql = steps.iter().enumerate().map(plan).collect::<Result<Vec<_>>>()?;
        let mut done = 0;
        if let Some(approved) = approved {
            same(&sql, approved)?;
            for one in &sql {
                self.db.execute_batch(one)?;
            }
            self.db.execute_batch("COMMIT")?;
            done = sql.len();
        }
        Ok(Built { sql, done, why: None })
    }

    /// `made` is when an earlier change makes the table.
    fn plan(&self, table: &str, change: &Alter, made: bool) -> Result<String> {
        let kind: Option<String> = self
            .db
            .prepare("SELECT type FROM pragma_table_list WHERE schema = 'main' AND name = ? COLLATE NOCASE")?
            .query_map([table], |r| r.get(0))?
            .next()
            .transpose()?;
        let new = matches!(change, Alter::CreateTable { .. });
        match kind.as_deref() {
            Some(_) if new => return Err(taken(table)),
            None if !new && !made => return Err(Error::NotFound(table.to_owned())),
            None | Some("table") => {}
            _ => return Err(Error::Unsupported(table.to_owned(), "it is not an ordinary table".into())),
        }
        let place = |to: &LinkTo| quote(&to.table);
        let start = format!("ALTER TABLE {}", quote(table));
        Ok(match change {
            Alter::RenameTable { to } => format!("{start} RENAME TO {}", quote(to)),
            Alter::CreateTable { columns } => {
                // It numbers a single INTEGER key by itself, and nothing else.
                let keys = columns.iter().filter(|c| c.key).count();
                if columns
                    .iter()
                    .any(|c| c.counts && (keys > 1 || !c.kind.trim().eq_ignore_ascii_case("integer")))
                {
                    let why = "SQLite only numbers a primary key that is one INTEGER column";
                    return Err(Error::BadChange(why.into()));
                }
                create_table(&quote(table), columns, "", quote, place)
            }
            Alter::AddLink { .. } => {
                let why = "SQLite can only link a column when it is added";
                return Err(Error::Unsupported(table.to_owned(), why.into()));
            }
            Alter::AddColumn { name, kind, required, default, to } => {
                let column = new_column(&quote(name), kind, *required, default.as_deref());
                let link = to.as_ref().map_or(String::new(), |to| format!(" {}", to.sql(&place(to), quote)));
                format!("{start} ADD COLUMN {column}{link}")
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
            Alter::DropIndex { name } => {
                let of: Option<(String, Option<String>)> = self
                    .db
                    .prepare(
                        "SELECT tbl_name, sql FROM sqlite_schema WHERE type = 'index' AND name = ? COLLATE NOCASE",
                    )?
                    .query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .next()
                    .transpose()?;
                match of {
                    Some((of, _)) if !of.eq_ignore_ascii_case(table) => {
                        return Err(Error::NotFound(name.clone()));
                    }
                    None => return Err(Error::NotFound(name.clone())),
                    Some((_, None)) => {
                        let why = "it belongs to a rule of the table, and SQLite can't take that off";
                        return Err(Error::Unsupported(name.clone(), why.into()));
                    }
                    Some(_) => format!("DROP INDEX {}", quote(name)),
                }
            }
            Alter::DropLink { .. } => {
                let why = "SQLite can't take a link off a table";
                return Err(Error::Unsupported(table.to_owned(), why.into()));
            }
        })
    }
}
