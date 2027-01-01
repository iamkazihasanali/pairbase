//! The columns, indexes and links of a PostgreSQL table.

use tokio_postgres::Transaction;

use crate::{About, ColumnInfo, IndexInfo, Link, Result};

pub(super) async fn read(tx: &Transaction<'_>, oid: u32, about: &mut About) -> Result<()> {
    let columns = tx
        .query(
            "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod),
                    EXISTS (SELECT FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary
                            AND a.attnum = ANY (i.indkey::int2[])),
                    NOT a.attnotnull, pg_get_expr(d.adbin, d.adrelid), a.attgenerated <> '',
                    a.attidentity <> '', col_description(a.attrelid, a.attnum)
             FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
             WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
            &[&oid],
        )
        .await?;
    about.columns = columns
        .iter()
        .map(|r| {
            let (value, computed): (Option<String>, bool) = (r.get(4), r.get(5));
            let (computed, default) = if computed { (value, None) } else { (None, value) };
            ColumnInfo {
                name: r.get(0),
                kind: r.get(1),
                key: r.get(2),
                can_be_empty: r.get(3),
                default,
                computed,
                counts: r.get(6),
                comment: r.get(7),
            }
        })
        .collect();
    let indexes = tx
        .query(
            "SELECT c.relname::text,
                    ARRAY(SELECT pg_get_indexdef(i.indexrelid, k, true)
                          FROM generate_series(1, i.indnkeyatts::int) k ORDER BY k),
                    i.indisunique, i.indisprimary, pg_get_expr(i.indpred, i.indrelid)
             FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid
             WHERE i.indrelid = $1 ORDER BY NOT i.indisprimary, 1",
            &[&oid],
        )
        .await?;
    about.indexes = indexes
        .iter()
        .map(|r| IndexInfo {
            name: r.get(0),
            columns: r.get(1),
            unique: r.get(2),
            primary: r.get(3),
            only: r.get(4),
        })
        .collect();
    // Links of the parts of a split table repeat those of the whole.
    let links = tx
        .query(
            "SELECT l.incoming, n.nspname::text, c.relname::text,
                    ARRAY(SELECT a.attname::text FROM unnest(l.own) WITH ORDINALITY u(num, place)
                          JOIN pg_attribute a ON a.attrelid = $1 AND a.attnum = u.num ORDER BY u.place),
                    ARRAY(SELECT a.attname::text FROM unnest(l.theirs) WITH ORDINALITY u(num, place)
                          JOIN pg_attribute a ON a.attrelid = l.other AND a.attnum = u.num ORDER BY u.place),
                    l.conname::text
             FROM (SELECT false AS incoming, conname, confrelid AS other, conkey AS own, confkey AS theirs
                   FROM pg_constraint WHERE contype = 'f' AND conparentid = 0 AND conrelid = $1
                   UNION ALL
                   SELECT true, conname, conrelid, confkey, conkey
                   FROM pg_constraint WHERE contype = 'f' AND conparentid = 0 AND confrelid = $1) l
             JOIN pg_class c ON c.oid = l.other JOIN pg_namespace n ON n.oid = c.relnamespace
             ORDER BY l.incoming, 2, 3, l.conname",
            &[&oid],
        )
        .await?;
    about.links = links
        .iter()
        .map(|r| Link {
            name: r.get(5),
            incoming: r.get(0),
            schema: r.get(1),
            table: r.get(2),
            columns: r.get(3),
            theirs: r.get(4),
        })
        .collect();
    Ok(())
}
