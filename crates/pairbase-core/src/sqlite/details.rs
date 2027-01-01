//! The columns, indexes and links of a SQLite table.

use std::collections::HashMap;

use super::Session;
use crate::{About, ColumnInfo, IndexInfo, Link, Result};

impl Session<'_> {
    pub(super) fn details(&self, name: &str, about: &mut About) -> Result<()> {
        let (table, _) = self.table(None, name)?;
        let mut query = self.db.prepare(
            "SELECT name, dflt_value FROM pragma_table_xinfo(?1, 'main') WHERE dflt_value IS NOT NULL",
        )?;
        let mut defaults: HashMap<String, String> =
            query.query_map([name], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        about.columns = table
            .columns
            .iter()
            .map(|c| ColumnInfo {
                name: c.name.clone(),
                kind: c.ty.to_lowercase(),
                key: table.key.contains(&c.name),
                can_be_empty: c.can_be_empty,
                default: defaults.remove(&c.name),
                // SQLite only tells that it is, and the SQL has the rest.
                computed: c.generated.then(String::new),
                counts: c.counts,
                comment: None,
            })
            .collect();
        let mut query = self.db.prepare(
            "SELECT name, \"unique\", origin = 'pk', partial FROM pragma_index_list(?1, 'main')
             ORDER BY origin <> 'pk', name",
        )?;
        let indexes = query.query_map([name], |r| {
            Ok(IndexInfo {
                name: r.get(0)?,
                columns: vec![],
                unique: r.get(1)?,
                primary: r.get(2)?,
                only: r.get::<_, bool>(3)?.then(String::new),
            })
        })?;
        about.indexes = indexes.collect::<Result<_, _>>()?;
        let mut query = self.db.prepare(
            "SELECT coalesce(name, '(calculated)') FROM pragma_index_info(?1, 'main') ORDER BY seqno",
        )?;
        for index in &mut about.indexes {
            index.columns = query.query_map([&index.name], |r| r.get(0))?.collect::<Result<_, _>>()?;
        }
        // A link that names no columns points to the primary key.
        let to = "coalesce(f.\"to\", (SELECT p.name FROM pragma_table_info(f.\"table\") p WHERE p.pk = f.seq + 1), '')";
        for (incoming, sql) in [
            (
                false,
                format!(
                    "SELECT f.\"table\", f.id, f.\"from\", {to} FROM pragma_foreign_key_list(?1, 'main') f
                     ORDER BY 1, 2, f.seq"
                ),
            ),
            (
                true,
                format!(
                    "SELECT m.name, f.id, {to}, f.\"from\"
                     FROM sqlite_schema m, pragma_foreign_key_list(m.name, 'main') f
                     WHERE m.type = 'table' AND f.\"table\" = ?1 COLLATE NOCASE ORDER BY 1, 2, f.seq"
                ),
            ),
        ] {
            let mut query = self.db.prepare(&sql)?;
            let mut found = query.query([name])?;
            let mut last = None;
            while let Some(r) = found.next()? {
                let from: (String, i64) = (r.get(0)?, r.get(1)?);
                if last.as_ref() != Some(&from) {
                    let (schema, table) = (String::new(), from.0.clone());
                    about.links.push(Link {
                        name: None,
                        incoming,
                        schema,
                        table,
                        columns: vec![],
                        theirs: vec![],
                    });
                    last = Some(from);
                }
                if let Some(link) = about.links.last_mut() {
                    link.columns.push(r.get(2)?);
                    link.theirs.push(r.get(3)?);
                }
            }
        }
        Ok(())
    }
}
