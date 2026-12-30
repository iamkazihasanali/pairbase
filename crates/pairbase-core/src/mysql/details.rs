//! The columns, indexes and links of a MySQL or MariaDB table.

use mysql_async::Value as Raw;

use super::{Session, word};
use crate::{About, ColumnInfo, IndexInfo, Link, Result};

fn some(value: &Raw) -> Option<String> {
    Some(word(value)).filter(|t| *value != Raw::NULL && !t.is_empty())
}

impl Session {
    pub(super) async fn details(&mut self, table: &str, maria: bool, about: &mut About) -> Result<()> {
        about.columns = self
            .all(
                "SELECT COLUMN_NAME, COLUMN_TYPE, COLUMN_KEY, IS_NULLABLE, COLUMN_DEFAULT,
                        GENERATION_EXPRESSION, EXTRA, COLUMN_COMMENT
                 FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?
                 ORDER BY ORDINAL_POSITION",
                vec![table.into()],
            )
            .await?
            .iter()
            .map(|r| ColumnInfo {
                name: word(&r[0]),
                kind: word(&r[1]),
                key: word(&r[2]) == "PRI",
                can_be_empty: word(&r[3]) == "YES",
                // MariaDB writes "no default" as the word, and text in quotes.
                default: match (&r[4], word(&r[4])) {
                    (Raw::NULL, _) => None,
                    (_, t) if maria && t == "NULL" => None,
                    (_, t) if t.is_empty() => Some("''".into()),
                    (_, t) => Some(t),
                },
                computed: some(&r[5]),
                counts: word(&r[6]).to_lowercase().contains("auto_increment"),
                comment: some(&r[7]),
            })
            .collect();
        let parts = self
            .all(
                "SELECT INDEX_NAME, NON_UNIQUE, COLUMN_NAME FROM information_schema.STATISTICS
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ?
                 ORDER BY INDEX_NAME <> 'PRIMARY', INDEX_NAME, SEQ_IN_INDEX",
                vec![table.into()],
            )
            .await?;
        for r in &parts {
            let name = word(&r[0]);
            let column = some(&r[2]).unwrap_or_else(|| "(calculated)".into());
            match about.indexes.last_mut() {
                Some(index) if index.name == name => index.columns.push(column),
                _ => about.indexes.push(IndexInfo {
                    primary: name == "PRIMARY",
                    name,
                    columns: vec![column],
                    unique: word(&r[1]) == "0",
                    only: None,
                }),
            }
        }
        for (incoming, sql) in [
            (
                false,
                "SELECT IF(REFERENCED_TABLE_SCHEMA = DATABASE(), '', REFERENCED_TABLE_SCHEMA),
                        REFERENCED_TABLE_NAME, CONSTRAINT_NAME, COLUMN_NAME, REFERENCED_COLUMN_NAME
                 FROM information_schema.KEY_COLUMN_USAGE
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = ? AND REFERENCED_TABLE_NAME IS NOT NULL
                 ORDER BY 1, 2, 3, ORDINAL_POSITION",
            ),
            (
                true,
                "SELECT IF(TABLE_SCHEMA = DATABASE(), '', TABLE_SCHEMA),
                        TABLE_NAME, CONSTRAINT_NAME, REFERENCED_COLUMN_NAME, COLUMN_NAME
                 FROM information_schema.KEY_COLUMN_USAGE
                 WHERE REFERENCED_TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_NAME = ?
                 ORDER BY 1, 2, 3, ORDINAL_POSITION",
            ),
        ] {
            let mut last = None;
            for r in self.all(sql, vec![table.into()]).await? {
                let from = (word(&r[0]), word(&r[1]), word(&r[2]));
                if last.as_ref() != Some(&from) {
                    let (schema, table, _) = from.clone();
                    about.links.push(Link { incoming, schema, table, columns: vec![], theirs: vec![] });
                    last = Some(from);
                }
                if let Some(link) = about.links.last_mut() {
                    link.columns.push(word(&r[3]));
                    link.theirs.push(word(&r[4]));
                }
            }
        }
        Ok(())
    }
}
