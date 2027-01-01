use super::{Mysql, Session, word};
use crate::{Map, MapColumn, MapLink, MapTable, Result, map::Places};

impl Mysql {
    pub async fn map(&mut self) -> Result<Map> {
        let mut session = self.start(false, 30).await?;
        let done = session.map().await;
        self.end(session, done).await
    }
}

impl Session {
    async fn map(&mut self) -> Result<Map> {
        let tables = self.tables().await?;
        let tables: Vec<_> = tables
            .into_iter()
            .map(|t| MapTable { schema: t.schema, name: t.name, view: t.view, columns: vec![] })
            .collect();
        let places = Places::new(&tables);
        let mut map = Map { tables, links: vec![] };
        let columns = self
            .all(
                "SELECT TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, COLUMN_KEY FROM information_schema.COLUMNS
                 WHERE TABLE_SCHEMA = DATABASE() ORDER BY TABLE_NAME, ORDINAL_POSITION",
                vec![],
            )
            .await?;
        for r in &columns {
            if let Some(at) = places.find(&word(&r[0])) {
                map.tables[at].columns.push(MapColumn {
                    name: word(&r[1]),
                    kind: word(&r[2]),
                    key: word(&r[3]) == "PRI",
                });
            }
        }
        let links = self
            .all(
                "SELECT TABLE_NAME, CONSTRAINT_NAME, REFERENCED_TABLE_NAME, COLUMN_NAME, REFERENCED_COLUMN_NAME
                 FROM information_schema.KEY_COLUMN_USAGE
                 WHERE TABLE_SCHEMA = DATABASE() AND REFERENCED_TABLE_SCHEMA = DATABASE()
                 ORDER BY 1, 2, ORDINAL_POSITION",
                vec![],
            )
            .await?;
        let mut last = None;
        for r in &links {
            let (Some(from), Some(to)) = (places.find(&word(&r[0])), places.find(&word(&r[2]))) else {
                continue;
            };
            let name = Some((from, word(&r[1])));
            if last != name {
                map.links.push(MapLink {
                    name: Some(word(&r[1])),
                    from,
                    to,
                    columns: vec![],
                    theirs: vec![],
                });
                last = name;
            }
            if let Some(link) = map.links.last_mut() {
                link.columns.push(word(&r[3]));
                link.theirs.push(word(&r[4]));
            }
        }
        Ok(map)
    }
}
