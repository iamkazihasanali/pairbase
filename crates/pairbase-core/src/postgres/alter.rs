//! Changing how a PostgreSQL table is built.

use super::{Postgres, quote};
use crate::alter::{Alter, new_column, same};
use crate::{Error, Result};

/// How long this may take, in seconds. It is all undone if it takes longer.
const SLOW: u32 = 290;

impl Postgres {
    /// The SQL for a change, and with `approved` also runs it, all or nothing.
    pub async fn alter(
        &mut self,
        (schema, table): (&str, &str),
        change: &Alter,
        approved: Option<&[String]>,
    ) -> Result<Vec<String>> {
        let build = self.client.build_transaction().read_only(approved.is_none());
        let tx = build.start().await?;
        tx.batch_execute(&format!("SET LOCAL statement_timeout = '{SLOW}s'")).await?;
        let kind = tx
            .query_opt(
                "SELECT c.relkind::text FROM pg_catalog.pg_class c
                 JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = $1::text AND c.relname = $2::text",
                &[&schema, &table],
            )
            .await?
            .ok_or_else(|| Error::NotFound(table.to_owned()))?;
        if !matches!(kind.get::<_, &str>(0), "r" | "p") {
            return Err(Error::Unsupported(table.to_owned(), "it is not an ordinary table".into()));
        }
        let at = format!("{}.{}", quote(schema), quote(table));
        let start = format!("ALTER TABLE {at}");
        let sql = match change {
            Alter::RenameTable { to } => vec![format!("{start} RENAME TO {}", quote(to))],
            Alter::AddColumn { name, kind, required, default } => {
                let column = new_column(&quote(name), kind, *required, default.as_deref());
                vec![format!("{start} ADD COLUMN {column}")]
            }
            Alter::ChangeColumn { column, name, kind, required, default } => {
                let mut all = vec![];
                let on = format!("{start} ALTER COLUMN {}", quote(column));
                let default = default.as_deref().map(str::trim);
                // An old default may not fit the new type.
                if default == Some("") || default.is_some() && kind.is_some() {
                    all.push(format!("{on} DROP DEFAULT"));
                }
                if let Some(kind) = kind {
                    all.push(format!("{on} TYPE {}", kind.trim()));
                }
                if let Some(value) = default.filter(|v| !v.is_empty()) {
                    all.push(format!("{on} SET DEFAULT {value}"));
                }
                if let Some(required) = required {
                    all.push(format!("{on} {} NOT NULL", if *required { "SET" } else { "DROP" }));
                }
                if let Some(name) = name {
                    all.push(format!("{start} RENAME COLUMN {} TO {}", quote(column), quote(name)));
                }
                all
            }
            Alter::DropColumn { column } => vec![format!("{start} DROP COLUMN {}", quote(column))],
            Alter::AddIndex { name, columns, unique } => {
                let columns: Vec<_> = columns.iter().map(|c| quote(c)).collect();
                let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
                vec![format!("CREATE {kind} {} ON {at} ({})", quote(name), columns.join(", "))]
            }
            Alter::DropIndex { name } => {
                // An index that belongs to a rule can only go together with it.
                let rule = tx
                    .query_opt(
                        "SELECT o.conname::text FROM pg_catalog.pg_class i
                         JOIN pg_catalog.pg_namespace n ON n.oid = i.relnamespace
                         LEFT JOIN pg_catalog.pg_constraint o ON o.conindid = i.oid AND o.contype IN ('p', 'u', 'x')
                         WHERE n.nspname = $1::text AND i.relname = $2::text",
                        &[&schema, &name],
                    )
                    .await?
                    .ok_or_else(|| Error::NotFound(name.clone()))?;
                vec![match rule.get::<_, Option<String>>(0) {
                    Some(rule) => format!("{start} DROP CONSTRAINT {}", quote(&rule)),
                    None => format!("DROP INDEX {}.{}", quote(schema), quote(name)),
                }]
            }
        };
        if let Some(approved) = approved {
            same(&sql, approved)?;
            for one in &sql {
                tx.execute(one.as_str(), &[]).await?;
            }
            tx.commit()
                .await
                .map_err(|e| if e.is_closed() { Error::Unclear(e.to_string()) } else { Error::from(e) })?;
        }
        Ok(sql)
    }
}
