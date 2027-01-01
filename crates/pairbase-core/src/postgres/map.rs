use std::collections::HashMap;

use super::Postgres;
use crate::{Map, MapColumn, MapLink, MapTable, Result};

impl Postgres {
    pub async fn map(&mut self) -> Result<Map> {
        let tx = self.looking(30).await?;
        let found = tx
            .query(
                "SELECT c.oid, n.nspname::text, c.relname::text, c.relkind IN ('v', 'm')
                 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                 WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition
                       AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'
                       AND has_schema_privilege(n.oid, 'USAGE') AND has_table_privilege(c.oid, 'SELECT')
                 ORDER BY n.nspname <> 'public', 2, 3",
                &[],
            )
            .await?;
        let mut map = Map::default();
        let mut places: HashMap<u32, usize> = HashMap::new();
        let mut oids: Vec<u32> = vec![];
        for r in found {
            places.insert(r.get(0), map.tables.len());
            oids.push(r.get(0));
            map.tables.push(MapTable { schema: r.get(1), name: r.get(2), view: r.get(3), columns: vec![] });
        }
        let columns = tx
            .query(
                "SELECT a.attrelid, a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod),
                        coalesce(a.attnum = ANY (i.indkey::int2[]), false)
                 FROM pg_catalog.pg_attribute a
                      LEFT JOIN pg_catalog.pg_index i ON i.indrelid = a.attrelid AND i.indisprimary
                 WHERE a.attrelid = ANY ($1) AND a.attnum > 0 AND NOT a.attisdropped
                 ORDER BY a.attrelid, a.attnum",
                &[&oids],
            )
            .await?;
        for r in columns {
            if let Some(&at) = places.get(&r.get::<_, u32>(0)) {
                map.tables[at].columns.push(MapColumn { name: r.get(1), kind: r.get(2), key: r.get(3) });
            }
        }
        // Links of the parts of a split table repeat those of the whole.
        let links = tx
            .query(
                "SELECT f.conrelid, f.confrelid,
                        ARRAY(SELECT a.attname::text FROM unnest(f.conkey) WITH ORDINALITY u(num, place)
                              JOIN pg_catalog.pg_attribute a ON a.attrelid = f.conrelid AND a.attnum = u.num
                              ORDER BY u.place),
                        ARRAY(SELECT a.attname::text FROM unnest(f.confkey) WITH ORDINALITY u(num, place)
                              JOIN pg_catalog.pg_attribute a ON a.attrelid = f.confrelid AND a.attnum = u.num
                              ORDER BY u.place),
                        f.conname::text
                 FROM pg_catalog.pg_constraint f
                 WHERE f.contype = 'f' AND f.conparentid = 0
                       AND f.conrelid = ANY ($1) AND f.confrelid = ANY ($1)
                 ORDER BY f.conrelid, f.conname",
                &[&oids],
            )
            .await?;
        for r in links {
            let place = |i| places.get(&r.get::<_, u32>(i)).copied();
            if let (Some(from), Some(to)) = (place(0), place(1)) {
                map.links.push(MapLink { name: r.get(4), from, to, columns: r.get(2), theirs: r.get(3) });
            }
        }
        Ok(map)
    }
}
