//! A SQLite file or table as SQL.

use super::{Session, Sqlite, quote};
use crate::{
    About, Dumped, Error, Result,
    dump::{Out, SLOW, size},
};

impl Sqlite {
    pub async fn dump(&mut self, only: Option<&str>, mut out: Out) -> Result<Dumped> {
        let only = only.map(str::to_owned);
        self.work(false, SLOW.into(), move |s| {
            out.put("-- Made by Pairbase. Run it with sqlite3 in an empty file.\nPRAGMA foreign_keys = OFF;\nBEGIN;\n")?;
            s.script(only.as_deref(), &mut out)?;
            out.say("COMMIT")?;
            out.finish()
        })
        .await
    }

    pub async fn about(&mut self, only: Option<&str>) -> Result<About> {
        let only = only.map(str::to_owned);
        let (path, bytes) = (self.path.display().to_string(), self.path.metadata().map(|m| m.len()));
        self.work(false, 20, move |s| {
            let mut about = About::default();
            let Some(table) = only else {
                about.add("File", Some(path));
                about.add("Size", bytes.ok().and_then(|b| i64::try_from(b).ok()).map(size));
                about.add("SQLite", Some(rusqlite::version().into()));
                about.add("Encoding", Some(s.db.query_row("PRAGMA encoding", [], |r| r.get(0))?));
                return Ok(about);
            };
            let kind: Option<String> =
                s.db.prepare("SELECT type FROM pragma_table_list WHERE schema = 'main' AND name = ?")?
                    .query_map([&table], |r| r.get(0))?
                    .next()
                    .transpose()?;
            let kind = match kind.ok_or_else(|| Error::NotFound(table.clone()))?.as_str() {
                "view" => "View",
                "virtual" => "Virtual table",
                _ => "Table",
            };
            about.add("Kind", Some(kind.into()));
            let mut all = s.db.prepare(
                "SELECT sql FROM sqlite_schema WHERE tbl_name = ? COLLATE NOCASE AND sql IS NOT NULL
                 ORDER BY type NOT IN ('table', 'view'), rowid",
            )?;
            let all = all.query_map([&table], |r| r.get::<_, String>(0))?;
            let all: Vec<String> = all.collect::<Result<_, _>>()?;
            about.sql = Some(all.iter().map(|sql| format!("{sql};\n")).collect());
            s.details(&table, &mut about)?;
            Ok(about)
        })
        .await
    }
}

impl Session<'_> {
    fn script(&self, only: Option<&str>, out: &mut Out) -> Result<()> {
        // What a virtual table keeps in tables of its own is made by its module.
        let mut found = self.db.prepare(
            "SELECT s.type, s.name, s.sql, l.type FROM sqlite_schema s
             LEFT JOIN pragma_table_list l ON l.schema = 'main' AND l.name = s.tbl_name
             WHERE s.sql IS NOT NULL AND s.name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                   AND coalesce(l.type, '') <> 'shadow' AND (?1 IS NULL OR s.tbl_name = ?1 COLLATE NOCASE)
             ORDER BY s.type <> 'table', s.type <> 'index', s.type <> 'view', s.rowid",
        )?;
        let found = found.query_map([only], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        let found: Vec<(String, String, String, Option<String>)> = found.collect::<Result<_, _>>()?;
        if let (Some(only), true) = (only, found.is_empty()) {
            return Err(Error::NotFound(only.to_owned()));
        }
        for (kind, name, sql, of) in found {
            if of.as_deref() == Some("virtual") {
                if kind == "table" {
                    out.done.left.push(format!("{name} (a virtual table)"));
                }
                continue;
            }
            out.say_whole(&sql)?;
            if kind == "table" {
                self.copy(&name, out)?;
                out.done.tables += 1;
            }
        }
        Ok(())
    }

    fn copy(&self, table: &str, out: &mut Out) -> Result<()> {
        let mut columns = self
            .db
            .prepare("SELECT name FROM pragma_table_xinfo(?, 'main') WHERE hidden = 0 ORDER BY cid")?;
        let columns = columns.query_map([table], |r| r.get(0))?;
        let columns: Vec<String> = columns.collect::<Result<_, _>>()?;
        let names: Vec<_> = columns.iter().map(|c| quote(c)).collect();
        // `quote` would end a text at its first zero byte.
        let values: Vec<_> = names
            .iter()
            .map(|n| {
                format!(
                    "CASE WHEN typeof({n}) = 'text' AND instr({n}, char(0)) > 0
                          THEN 'CAST(x''' || hex({n}) || ''' AS TEXT)' ELSE quote({n}) END"
                )
            })
            .collect();
        out.rows_of(format!("INSERT INTO {} ({}) VALUES\n", quote(table), names.join(", ")));
        let sql = format!("SELECT '(' || {} || ')' FROM main.{}", values.join(" || ', ' || "), quote(table));
        let mut rows = self.db.prepare(&sql)?;
        let mut rows = rows.query([])?;
        while let Some(row) = rows.next()? {
            out.row(&row.get::<_, String>(0)?)?;
        }
        out.end_rows()?;
        let counted: bool = self.db.query_row(
            "SELECT count(*) > 0 FROM sqlite_schema WHERE name = 'sqlite_sequence'",
            [],
            |r| r.get(0),
        )?;
        if counted {
            // The highest number ever used, which may be of a row that is gone.
            let mut at = self.db.prepare("SELECT quote(name), seq FROM sqlite_sequence WHERE name = ?")?;
            let at = at.query_map([table], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for at in at {
                let (name, seq) = at?;
                out.say(&format!("DELETE FROM sqlite_sequence WHERE name = {name}"))?;
                out.say(&format!("INSERT INTO sqlite_sequence (name, seq) VALUES ({name}, {seq})"))?;
            }
        }
        Ok(())
    }
}
