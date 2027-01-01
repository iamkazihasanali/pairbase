use rusqlite::ErrorCode;

use super::{Session, Sqlite};
use crate::{Map, MapColumn, MapLink, MapTable, Result, map::Places};

impl Sqlite {
    pub async fn map(&mut self) -> Result<Map> {
        let tables = self.tables().await?;
        let tables = tables
            .into_iter()
            .map(|t| MapTable { schema: t.schema, name: t.name, view: t.view, columns: vec![] })
            .collect();
        self.work(false, 30, move |s| s.map(tables)).await
    }
}

impl Session<'_> {
    fn map(&self, mut tables: Vec<MapTable>) -> Result<Map> {
        let mut query = self.db.prepare(
            "SELECT name, lower(type), pk > 0 FROM pragma_table_xinfo(?1, 'main') WHERE hidden <> 1 ORDER BY cid",
        )?;
        for table in &mut tables {
            let columns = query
                .query_map([&table.name], |r| {
                    Ok(MapColumn { name: r.get(0)?, kind: r.get(1)?, key: r.get(2)? })
                })
                .and_then(Iterator::collect);
            table.columns = match columns {
                Ok(columns) => columns,
                Err(e) if e.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) => {
                    return Err(e.into());
                }
                // Such as a view of a table that is gone. It has no columns, and the others still do.
                Err(_) => vec![],
            };
        }
        let places = Places::new(&tables);
        let mut links: Vec<MapLink> = vec![];
        // A link that names no columns points to the primary key.
        let mut query = self.db.prepare(
            "SELECT f.id, f.\"table\", f.\"from\", coalesce(f.\"to\",
                    (SELECT p.name FROM pragma_table_info(f.\"table\") p WHERE p.pk = f.seq + 1), '')
             FROM pragma_foreign_key_list(?1, 'main') f ORDER BY f.id, f.seq",
        )?;
        for (from, table) in tables.iter().enumerate().filter(|(_, t)| !t.view) {
            let mut found = query.query([&table.name])?;
            let mut last = None;
            while let Some(r) = found.next()? {
                let Some(to) = places.find(&r.get::<_, String>(1)?) else { continue };
                let id: Option<i64> = Some(r.get(0)?);
                if last != id {
                    links.push(MapLink { name: None, from, to, columns: vec![], theirs: vec![] });
                    last = id;
                }
                if let Some(link) = links.last_mut() {
                    link.columns.push(r.get(2)?);
                    link.theirs.push(r.get(3)?);
                }
            }
        }
        Ok(Map { tables, links })
    }
}
