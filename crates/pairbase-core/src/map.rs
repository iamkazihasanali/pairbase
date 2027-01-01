//! Every table of a database and how they link, for a diagram.

use std::collections::HashMap;

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Map {
    pub tables: Vec<MapTable>,
    pub links: Vec<MapLink>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapTable {
    pub schema: Option<String>,
    pub name: String,
    pub view: bool,
    pub columns: Vec<MapColumn>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapColumn {
    pub name: String,
    pub kind: String,
    /// Part of the primary key.
    pub key: bool,
}

/// A foreign key, by the positions of its two tables.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MapLink {
    /// What the database calls it. SQLite doesn't tell.
    pub name: Option<String>,
    pub from: usize,
    pub to: usize,
    pub columns: Vec<String>,
    pub theirs: Vec<String>,
}

/// Finds tables by name. The case can differ, if the database doesn't mind.
pub(crate) struct Places(HashMap<String, usize>);

impl Places {
    pub fn new(tables: &[MapTable]) -> Self {
        let exact = tables.iter().enumerate().map(|(i, t)| (t.name.clone(), i));
        let mut all: HashMap<_, _> =
            tables.iter().enumerate().map(|(i, t)| (t.name.to_lowercase(), i)).collect();
        all.extend(exact);
        Self(all)
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.0.get(name).or_else(|| self.0.get(&name.to_lowercase())).copied()
    }
}
