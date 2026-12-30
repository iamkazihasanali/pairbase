//! A PostgreSQL database or table as SQL. The server puts its own definitions
//! and values into words, so nothing has to be understood here.

use futures_util::TryStreamExt;
use tokio_postgres::{IsolationLevel, Transaction, types::ToSql};

use super::{Postgres, quote};
use crate::{
    About, Dumped, Error, Result,
    dump::{Out, SLOW, size},
};

const HEAD: &str = "-- Made by Pairbase. Run it with psql in an empty database.
-- Not in here: functions, triggers, access rights, row-level security, comments and domains.
SET client_encoding = 'UTF8';
SET standard_conforming_strings = on;
SET datestyle = 'ISO, YMD';
SET intervalstyle = 'postgres';
SET timezone = 'UTC';
SET xmloption = 'content';
SET check_function_bodies = off;
SELECT pg_catalog.set_config('search_path', '', false);
BEGIN;
";

struct Relation {
    oid: u32,
    schema: String,
    /// Quoted, with its schema.
    name: String,
    kind: String,
    unlogged: bool,
    parts: Option<String>,
}

impl Postgres {
    pub async fn dump(&mut self, only: Option<(&str, &str)>, mut out: Out) -> Result<Dumped> {
        let tx = self.reading_all().await?;
        out.put(HEAD)?;
        script(&tx, only, &mut out).await?;
        out.finish()
    }

    pub async fn about(&mut self, only: Option<(&str, &str)>) -> Result<About> {
        let tx = self.reading_all().await?;
        let mut about = About::default();
        let Some((schema, table)) = only else {
            let r = tx
                .query_one(
                    "SELECT current_setting('server_version'), pg_get_userbyid(d.datdba)::text,
                            pg_encoding_to_char(d.encoding)::text, d.datcollate::text,
                            CASE WHEN has_database_privilege(d.oid, 'CONNECT') THEN pg_database_size(d.oid) END
                     FROM pg_database d WHERE d.datname = current_database()",
                    &[],
                )
                .await?;
            about.add("Server", r.get::<_, Option<String>>(0).map(|v| format!("PostgreSQL {v}")));
            about.add("Size", r.get::<_, Option<i64>>(4).map(size));
            about.add("Owner", r.get(1));
            about.add("Encoding", r.get(2));
            about.add("Collation", r.get(3));
            return Ok(about);
        };
        let r = tx
            .query_opt(
                "SELECT c.relkind::text, pg_get_userbyid(c.relowner)::text,
                        (SELECT sum(pg_table_size(p))::int8 FROM (SELECT c.oid UNION SELECT relid FROM pg_partition_tree(c.oid)) x(p)),
                        (SELECT sum(pg_indexes_size(p))::int8 FROM (SELECT c.oid UNION SELECT relid FROM pg_partition_tree(c.oid)) x(p)),
                        obj_description(c.oid, 'pg_class'), c.oid
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
                 WHERE n.nspname = $1::text AND c.relname = $2::text",
                &[&schema, &table],
            )
            .await?
            .ok_or_else(|| Error::NotFound(table.to_owned()))?;
        let kind: String = r.get(0);
        let what = match kind.as_str() {
            "v" => "View",
            "m" => "Materialized view",
            "p" => "Partitioned table",
            "f" => "Foreign table",
            _ => "Table",
        };
        about.add("Kind", Some(what.into()));
        about.add("Schema", Some(schema.into()));
        if kind != "v" && kind != "f" {
            about.add("Size of the rows", r.get::<_, Option<i64>>(2).map(size));
            about.add("Size of the indexes", r.get::<_, Option<i64>>(3).map(size));
        }
        about.add("Owner", r.get(1));
        about.add("Comment", r.get(4));
        super::details::read(&tx, r.get(5), &mut about).await?;
        let mut out = Out::new(None);
        script(&tx, only, &mut out).await?;
        about.sql = Some(out.text).filter(|t| !t.is_empty());
        Ok(about)
    }

    /// Everything is read as it was at one moment.
    async fn reading_all(&mut self) -> Result<Transaction<'_>> {
        let build = self.client.build_transaction().isolation_level(IsolationLevel::RepeatableRead);
        let tx = build.read_only(true).start().await?;
        // Without a search path, every name is written out in full.
        tx.batch_execute(&format!(
            "SET LOCAL statement_timeout = '{SLOW}s'; SET LOCAL search_path = pg_catalog"
        ))
        .await?;
        Ok(tx)
    }
}

/// Runs every statement a query puts together.
async fn say_all(
    tx: &Transaction<'_>,
    out: &mut Out,
    sql: &str,
    values: &[&(dyn ToSql + Sync)],
) -> Result<()> {
    for row in tx.query(sql, values).await? {
        out.say(row.get(0))?;
    }
    Ok(())
}

async fn relations(tx: &Transaction<'_>, only: Option<(&str, &str)>, out: &mut Out) -> Result<Vec<Relation>> {
    let (schema, table) = only.unzip();
    let found = tx
        .query(
            "SELECT c.oid, n.nspname::text, c.relname::text, c.relkind::text, c.relpersistence = 'u',
                    CASE WHEN c.relkind = 'p' THEN pg_get_partkeydef(c.oid) END,
                    has_schema_privilege(n.oid, 'USAGE') AND has_table_privilege(c.oid, 'SELECT')
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition
                   AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
                   AND ($1::text IS NULL OR n.nspname = $1::text AND c.relname = $2::text)
                   AND NOT EXISTS (SELECT FROM pg_depend d WHERE d.classid = 'pg_class'::regclass
                                   AND d.objid = c.oid AND d.deptype = 'e')
             ORDER BY c.oid",
            &[&schema, &table],
        )
        .await?;
    let mut all = vec![];
    for r in found {
        let (schema, name, kind): (String, String, String) = (r.get(1), r.get(2), r.get(3));
        if !r.get::<_, bool>(6) {
            out.done.left.push(format!("{schema}.{name} (no permission to read it)"));
        } else if kind == "f" {
            out.done.left.push(format!("{schema}.{name} (its rows are on another server)"));
        } else {
            all.push(Relation {
                oid: r.get(0),
                name: format!("{}.{}", quote(&schema), quote(&name)),
                schema,
                kind,
                unlogged: r.get(4),
                parts: r.get(5),
            });
        }
    }
    if let Some(table) = table
        && all.is_empty()
        && out.with_rows()
    {
        return Err(Error::Unsupported(table.into(), "it can't be written as SQL".into()));
    }
    Ok(all)
}

async fn script(tx: &Transaction<'_>, only: Option<(&str, &str)>, out: &mut Out) -> Result<()> {
    let whole = only.is_none();
    let all = relations(tx, only, out).await?;
    let (tables, views): (Vec<_>, Vec<_>) = all.iter().partition(|r| r.kind == "r" || r.kind == "p");
    let oids: Vec<u32> = tables.iter().map(|t| t.oid).collect();
    let every: Vec<u32> = all.iter().map(|t| t.oid).collect();

    if out.with_rows() {
        let mut schemas: Vec<&str> = all.iter().map(|r| r.schema.as_str()).collect();
        let more = tx
            .query(
                "SELECT DISTINCT n.nspname::text FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                 JOIN pg_attribute a ON a.atttypid IN (t.oid, t.typarray)
                 WHERE t.typtype = 'e' AND a.attrelid = ANY($1)
                 UNION SELECT n.nspname::text FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace
                 WHERE $2 UNION SELECT n.nspname::text FROM pg_class s JOIN pg_namespace n ON n.oid = s.relnamespace
                 WHERE s.relkind = 'S' AND $2 AND n.nspname !~ '^pg_'",
                &[&oids, &whole],
            )
            .await?;
        schemas.extend(more.iter().map(|r| r.get::<_, &str>(0)));
        schemas.sort_unstable();
        schemas.dedup();
        for schema in schemas.iter().filter(|s| **s != "public" && **s != "pg_catalog") {
            out.say(&format!("CREATE SCHEMA IF NOT EXISTS {}", quote(schema)))?;
        }
        if whole {
            say_all(
                tx,
                out,
                "SELECT format('CREATE EXTENSION IF NOT EXISTS %I WITH SCHEMA %I', e.extname, n.nspname)
                 FROM pg_extension e JOIN pg_namespace n ON n.oid = e.extnamespace
                 WHERE n.nspname <> 'pg_catalog' ORDER BY e.oid",
                &[],
            )
            .await?;
        }
    }
    say_all(
        tx,
        out,
        "SELECT format('CREATE TYPE %s AS ENUM (%s)', format_type(t.oid, NULL),
                       (SELECT string_agg(quote_literal(e.enumlabel), ', ' ORDER BY e.enumsortorder)
                        FROM pg_enum e WHERE e.enumtypid = t.oid))
         FROM pg_type t WHERE t.typtype = 'e'
              AND EXISTS (SELECT FROM pg_attribute a WHERE a.attrelid = ANY($1)
                          AND a.atttypid IN (t.oid, t.typarray))
              AND NOT EXISTS (SELECT FROM pg_depend d WHERE d.classid = 'pg_type'::regclass
                              AND d.objid = t.oid AND d.deptype = 'e')
         ORDER BY t.oid",
        &[&oids],
    )
    .await?;
    let counters = tx
        .query(
            "SELECT format('%I.%I', n.nspname, s.relname),
                    format('AS %s INCREMENT BY %s MINVALUE %s MAXVALUE %s START WITH %s CACHE %s%s',
                           format_type(q.seqtypid, NULL), q.seqincrement, q.seqmin, q.seqmax, q.seqstart,
                           q.seqcache, CASE WHEN q.seqcycle THEN ' CYCLE' ELSE '' END),
                    has_sequence_privilege(s.oid, 'SELECT') AND has_schema_privilege(n.oid, 'USAGE'),
                    (SELECT format('%I.%I.%I', tn.nspname, t.relname, a.attname)
                     FROM pg_depend d JOIN pg_class t ON t.oid = d.refobjid
                     JOIN pg_namespace tn ON tn.oid = t.relnamespace
                     JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = d.refobjsubid
                     WHERE d.classid = 'pg_class'::regclass AND d.objid = s.oid AND d.deptype = 'a'
                           AND d.refclassid = 'pg_class'::regclass AND t.oid = ANY($1) LIMIT 1),
                    (SELECT format('pg_catalog.pg_get_serial_sequence(%L, %L)',
                                   format('%I.%I', tn.nspname, t.relname), a.attname)
                     FROM pg_depend d JOIN pg_class t ON t.oid = d.refobjid
                     JOIN pg_namespace tn ON tn.oid = t.relnamespace
                     JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = d.refobjsubid
                     WHERE d.classid = 'pg_class'::regclass AND d.objid = s.oid AND d.deptype = 'i'
                           AND d.refclassid = 'pg_class'::regclass AND t.oid = ANY($1) LIMIT 1)
             FROM pg_class s JOIN pg_namespace n ON n.oid = s.relnamespace
             JOIN pg_sequence q ON q.seqrelid = s.oid
             WHERE EXISTS (SELECT FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = s.oid
                           AND d.refclassid = 'pg_class'::regclass AND d.refobjid = ANY($1)
                           AND d.deptype IN ('a', 'i'))
                OR EXISTS (SELECT FROM pg_depend d JOIN pg_attrdef x
                           ON d.classid = 'pg_attrdef'::regclass AND d.objid = x.oid
                           WHERE d.refclassid = 'pg_class'::regclass AND d.refobjid = s.oid
                                 AND x.adrelid = ANY($1))
                OR $2 AND n.nspname !~ '^pg_' AND NOT EXISTS (SELECT FROM pg_depend d
                       WHERE d.classid = 'pg_class'::regclass AND d.objid = s.oid
                             AND d.deptype IN ('a', 'i', 'e'))
             ORDER BY s.oid",
            &[&oids, &whole],
        )
        .await?;
    for r in counters.iter().filter(|r| r.get::<_, Option<&str>>(4).is_none()) {
        out.say(&format!("CREATE SEQUENCE {} {}", r.get::<_, &str>(0), r.get::<_, &str>(1)))?;
    }

    let mut fill = vec![];
    for table in &tables {
        let (columns, always) = make(tx, out, table).await?;
        fill.push((*table, columns, always));
    }
    out.done.tables = tables.len();
    if out.with_rows() {
        for (table, columns, always) in fill {
            copy(tx, out, table, &columns, always).await?;
        }
    }
    for r in &counters {
        let (name, inside): (&str, Option<&str>) = (r.get(0), r.get(4));
        if let Some(owner) = r.get::<_, Option<&str>>(3) {
            out.say(&format!("ALTER SEQUENCE {name} OWNED BY {owner}"))?;
        }
        if !out.with_rows() {
            continue;
        }
        if !r.get::<_, bool>(2) {
            out.done.left.push(format!("the position of the sequence {name} (no permission to read it)"));
            continue;
        }
        let at = tx.query_one(&format!("SELECT last_value, is_called FROM {name}"), &[]).await?;
        let quoted = format!("'{}'", name.replace('\'', "''"));
        out.say(&format!(
            "SELECT pg_catalog.setval({}, {}, {})",
            inside.unwrap_or(&quoted),
            at.get::<_, i64>(0),
            at.get::<_, bool>(1)
        ))?;
    }
    let constraints = |kinds: &str| {
        format!(
            "SELECT format('ALTER TABLE %I.%I ADD CONSTRAINT %I %s', n.nspname, c.relname, k.conname,
                           pg_get_constraintdef(k.oid))
             FROM pg_constraint k JOIN pg_class c ON c.oid = k.conrelid
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE k.conrelid = ANY($1) AND k.contype IN ({kinds}) AND k.conparentid = 0
             ORDER BY k.contype <> 'p', k.contype <> 'u', k.oid"
        )
    };
    say_all(tx, out, &constraints("'p', 'u', 'x', 'c'"), &[&oids]).await?;
    let indexes = "SELECT pg_get_indexdef(i.indexrelid) FROM pg_index i
         WHERE i.indrelid = ANY($1) AND i.indislive AND NOT EXISTS (
               SELECT FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.contype IN ('p', 'u', 'x'))
         ORDER BY i.indexrelid";
    say_all(tx, out, indexes, &[&oids]).await?;
    if whole {
        say_all(tx, out, &constraints("'f'"), &[&oids]).await?;
    }
    for view in views {
        let r = tx.query_one("SELECT pg_get_viewdef($1::oid)", &[&view.oid]).await?;
        let kind = if view.kind == "m" { "MATERIALIZED VIEW" } else { "VIEW" };
        out.say(&format!("CREATE {kind} {} AS\n{}", view.name, r.get::<_, &str>(0)))?;
    }
    let of_views: Vec<u32> = every.iter().filter(|o| !oids.contains(o)).copied().collect();
    say_all(tx, out, indexes, &[&of_views]).await?;
    if out.with_rows() {
        out.say("COMMIT")?;
    }
    if !whole {
        // The tables these point to may not be there, and the rest is good without them.
        say_all(tx, out, &constraints("'f'"), &[&oids]).await?;
    }
    Ok(())
}

/// Writes how a table is made. Returns the columns that rows are written
/// with, and whether one of them is normally numbered by the database.
async fn make(tx: &Transaction<'_>, out: &mut Out, table: &Relation) -> Result<(Vec<String>, bool)> {
    let columns = tx
        .query(
            "SELECT a.attname::text,
                    quote_ident(a.attname) || ' ' || format_type(a.atttypid, a.atttypmod)
                    || CASE WHEN a.attcollation <> 0 AND a.attcollation <> t.typcollation
                       THEN (SELECT format(' COLLATE %I.%I', n.nspname, l.collname) FROM pg_collation l
                             JOIN pg_namespace n ON n.oid = l.collnamespace WHERE l.oid = a.attcollation)
                       ELSE '' END
                    || CASE WHEN a.attgenerated <> ''
                            THEN ' GENERATED ALWAYS AS (' || pg_get_expr(d.adbin, d.adrelid) || ')'
                                 || CASE WHEN a.attgenerated = 's' THEN ' STORED' ELSE ' VIRTUAL' END
                            WHEN d.oid IS NOT NULL THEN ' DEFAULT ' || pg_get_expr(d.adbin, d.adrelid)
                            WHEN a.attidentity <> ''
                            THEN CASE WHEN a.attidentity = 'a' THEN ' GENERATED ALWAYS AS IDENTITY'
                                      ELSE ' GENERATED BY DEFAULT AS IDENTITY' END
                                 || coalesce((SELECT format(' (INCREMENT BY %s MINVALUE %s MAXVALUE %s START WITH %s)',
                                                            q.seqincrement, q.seqmin, q.seqmax, q.seqstart)
                                    FROM pg_depend p JOIN pg_sequence q ON q.seqrelid = p.objid
                                    WHERE p.classid = 'pg_class'::regclass AND p.deptype = 'i'
                                          AND p.refclassid = 'pg_class'::regclass
                                          AND p.refobjid = a.attrelid AND p.refobjsubid = a.attnum), '')
                            ELSE '' END
                    || CASE WHEN a.attnotnull THEN ' NOT NULL' ELSE '' END,
                    a.attgenerated <> '', a.attidentity <> ''
             FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid
             LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
             WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
            &[&table.oid],
        )
        .await?;
    let lines: Vec<&str> = columns.iter().map(|r| r.get(1)).collect();
    let parts = table.parts.as_ref().map(|p| format!(" PARTITION BY {p}")).unwrap_or_default();
    out.say(&format!(
        "CREATE {}TABLE {} (\n    {}\n){parts}",
        if table.unlogged { "UNLOGGED " } else { "" },
        table.name,
        lines.join(",\n    ")
    ))?;
    if table.parts.is_some() {
        say_all(
            tx,
            out,
            "SELECT format('CREATE TABLE %I.%I PARTITION OF %I.%I %s%s', n.nspname, c.relname, pn.nspname,
                           p.relname, pg_get_expr(c.relpartbound, c.oid),
                           CASE WHEN c.relkind = 'p' THEN ' PARTITION BY ' || pg_get_partkeydef(c.oid) ELSE '' END)
             FROM pg_partition_tree($1::oid::regclass) x JOIN pg_class c ON c.oid = x.relid
             JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_class p ON p.oid = x.parentrelid
             JOIN pg_namespace pn ON pn.oid = p.relnamespace
             WHERE x.level > 0 ORDER BY x.level, c.oid",
            &[&table.oid],
        )
        .await?;
    }
    let kept = columns.iter().filter(|r| !r.get::<_, bool>(2));
    Ok((kept.map(|r| r.get(0)).collect(), columns.iter().any(|r| r.get(3))))
}

async fn copy(
    tx: &Transaction<'_>,
    out: &mut Out,
    table: &Relation,
    columns: &[String],
    always: bool,
) -> Result<()> {
    if columns.is_empty() {
        return Ok(());
    }
    let names: Vec<_> = columns.iter().map(|c| quote(c)).collect();
    out.rows_of(format!(
        "INSERT INTO {} ({}){} VALUES\n",
        table.name,
        names.join(", "),
        if always { " OVERRIDING SYSTEM VALUE" } else { "" }
    ));
    let values: Vec<_> = names.iter().map(|n| format!("quote_nullable(t.{n}::text)")).collect();
    // A table that others inherit from would show their rows as its own.
    let only = if table.kind == "r" { "ONLY " } else { "" };
    let sql = format!("SELECT '(' || {} || ')' FROM {only}{} t", values.join(" || ', ' || "), table.name);
    let rows = tx.query_raw(&sql, std::iter::empty::<&str>()).await?;
    let mut rows = std::pin::pin!(rows);
    while let Some(row) = rows.try_next().await? {
        out.row(row.get(0))?;
    }
    out.end_rows()
}
