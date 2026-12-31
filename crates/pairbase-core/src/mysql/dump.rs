//! A MySQL or MariaDB database or table as SQL.

use mysql_async::{Value as Raw, prelude::Queryable};

use super::{Mysql, Session, quote, word};
use crate::{
    About, Dumped, Error, Result,
    dump::{Out, SLOW, size},
};

const HEAD: &str = "-- Made by Pairbase. Run it with mysql in an empty database.
-- Not in here: procedures, functions, triggers, events and access rights.
SET NAMES utf8mb4;
SET SESSION time_zone = '+00:00';
SET SESSION sql_mode = 'NO_AUTO_VALUE_ON_ZERO';
SET SESSION foreign_key_checks = 0;
SET SESSION unique_checks = 0;
";

impl Mysql {
    pub async fn dump(&mut self, only: Option<&str>, mut out: Out) -> Result<Dumped> {
        let mut session = self.start(false, SLOW).await?;
        let done = async {
            out.put(HEAD)?;
            session.script(only, &mut out).await?;
            out.say("SET SESSION unique_checks = 1")?;
            out.say("SET SESSION foreign_key_checks = 1")?;
            out.finish()
        }
        .await;
        self.end(session, done).await
    }

    pub async fn about(&mut self, only: Option<&str>) -> Result<About> {
        let maria = self.maria;
        let mut session = self.start(false, 20).await?;
        let done = session.about(only, maria).await;
        self.end(session, done).await
    }
}

fn number(value: &Raw) -> Option<i64> {
    word(value).split('.').next()?.parse().ok()
}

fn some(value: &Raw) -> Option<String> {
    (*value != Raw::NULL).then(|| word(value))
}

impl Session {
    async fn about(&mut self, only: Option<&str>, maria: bool) -> Result<About> {
        let mut about = About::default();
        let Some(table) = only else {
            let r = self
                .all(
                    "SELECT VERSION(), s.DEFAULT_CHARACTER_SET_NAME, s.DEFAULT_COLLATION_NAME,
                            (SELECT SUM(t.DATA_LENGTH + t.INDEX_LENGTH) FROM information_schema.TABLES t
                             WHERE t.TABLE_SCHEMA = DATABASE())
                     FROM information_schema.SCHEMATA s WHERE s.SCHEMA_NAME = DATABASE()",
                    vec![],
                )
                .await?;
            let r = r.first().ok_or_else(|| Error::NotFound("this database".into()))?;
            let server = if maria { "MariaDB" } else { "MySQL" };
            about.add("Server", Some(format!("{server} {}", word(&r[0]))));
            about.add("Size", number(&r[3]).map(size));
            about.add("Character set", some(&r[1]));
            about.add("Collation", some(&r[2]));
            return Ok(about);
        };
        let r = self
            .all(
                "SELECT TABLE_TYPE, ENGINE, DATA_LENGTH, INDEX_LENGTH, TABLE_COLLATION,
                        CAST(CREATE_TIME AS CHAR), TABLE_COMMENT
                 FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?",
                vec![table.into()],
            )
            .await?;
        let r = r.first().ok_or_else(|| Error::NotFound(table.to_owned()))?;
        let view = word(&r[0]) == "VIEW";
        about.add("Kind", Some(if view { "View" } else { "Table" }.into()));
        about.add("Engine", some(&r[1]));
        about.add("Size of the rows", number(&r[2]).map(size));
        about.add("Size of the indexes", number(&r[3]).map(size));
        about.add("Collation", some(&r[4]));
        about.add("Created", some(&r[5]).filter(|_| !view).map(|t| t + " UTC"));
        about.add("Comment", some(&r[6]).filter(|_| !view));
        about.sql = Some(self.made_by(table, view).await? + ";\n");
        self.details(table, maria, &mut about).await?;
        Ok(about)
    }

    /// The statement that makes a table or view, in the server's words.
    pub(super) async fn made_by(&mut self, name: &str, view: bool) -> Result<String> {
        let kind = if view { "VIEW" } else { "TABLE" };
        let found: Option<mysql_async::Row> =
            self.conn.query_first(format!("SHOW CREATE {kind} {}", quote(name))).await?;
        let sql = found.and_then(|r| r.unwrap().get(1).map(word));
        let sql = sql.ok_or_else(|| Error::NotFound(name.to_owned()))?;
        // The user who made a view may not exist elsewhere.
        Ok(match (view, sql.find(" DEFINER="), sql.find(" SQL SECURITY ")) {
            (true, Some(from), Some(to)) if from < to => format!("{}{}", &sql[..from], &sql[to..]),
            _ => sql,
        })
    }

    async fn script(&mut self, only: Option<&str>, out: &mut Out) -> Result<()> {
        let all = self.tables().await?;
        let all: Vec<_> = all.into_iter().filter(|t| only.is_none_or(|o| o == t.name)).collect();
        if let (Some(only), true) = (only, all.is_empty()) {
            return Err(Error::NotFound(only.to_owned()));
        }
        for table in all.iter().filter(|t| !t.view) {
            let sql = self.made_by(&table.name, false).await?;
            out.say(&sql)?;
            self.copy(&table.name, out).await?;
            out.done.tables += 1;
        }
        let mut views = vec![];
        for view in all.iter().filter(|t| t.view) {
            views.push((quote(&view.name), self.made_by(&view.name, true).await?));
        }
        // A view comes after those it reads from.
        while !views.is_empty() {
            let free = views.iter().position(|(name, sql)| {
                !views.iter().any(|(other, _)| other != name && sql.contains(other.as_str()))
            });
            out.say(&views.remove(free.unwrap_or(0)).1)?;
        }
        Ok(())
    }

    async fn copy(&mut self, table: &str, out: &mut Out) -> Result<()> {
        let columns = self
            .all(
                "SELECT COLUMN_NAME, DATA_TYPE FROM information_schema.COLUMNS
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?
                       AND COALESCE(GENERATION_EXPRESSION, '') = ''
                 ORDER BY ORDINAL_POSITION",
                vec![table.into()],
            )
            .await?;
        if columns.is_empty() {
            return Ok(());
        }
        let names: Vec<_> = columns.iter().map(|r| quote(&word(&r[0]))).collect();
        let values: Vec<_> = columns
            .iter()
            .zip(&names)
            .map(|(r, name)| {
                let value = match word(&r[1]).to_lowercase().as_str() {
                    "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "decimal" | "double"
                    | "year" => name.clone(),
                    "bit" => format!("CAST({name} AS UNSIGNED)"),
                    // On its own it would be rounded to six digits.
                    "float" => format!("({name} + 0e0)"),
                    "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "vector"
                    | "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
                    | "multipolygon" | "geomcollection" | "geometrycollection" => {
                        format!("CONCAT('x''', HEX({name}), '''')")
                    }
                    _ => return format!("QUOTE(CAST({name} AS CHAR CHARACTER SET utf8mb4))"),
                };
                format!("COALESCE({value}, 'NULL')")
            })
            .collect();
        out.rows_of(format!("INSERT INTO {} ({}) VALUES\n", quote(table), names.join(", ")));
        let sql = format!("SELECT CONCAT('(', {}, ')') FROM {}", values.join(", ', ', "), quote(table));
        let mut found = self.conn.query_iter(sql).await?;
        while let Some(row) = found.next().await? {
            let Some(Raw::Bytes(row)) = row.unwrap().pop() else {
                return Err(Error::Database(format!(
                    "a row of {table} is larger than the server's max_allowed_packet"
                )));
            };
            let row = String::from_utf8(row).map_err(|e| Error::Database(e.to_string()))?;
            out.row(&row)?;
        }
        out.end_rows()
    }
}
