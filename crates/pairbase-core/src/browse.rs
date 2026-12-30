use serde::{Deserialize, Serialize};

use crate::{Condition, Error, MAX_ROWS, Result};

/// The most characters of one value shown in a list. The whole value comes
/// with [`Look::full`].
pub(crate) const SHOWN: usize = 300;
/// Counting stops here, so that a huge table can't keep the database busy.
pub(crate) const MAX_COUNT: i64 = 100_000;
/// The most rows shown of an SQL query's result.
pub(crate) const MAX_RESULT: usize = 500;

/// A table, view or collection that can be looked at.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TableInfo {
    /// `None` for MongoDB.
    pub schema: Option<String>,
    pub name: String,
    pub view: bool,
    /// The database's own rough count, if it has one.
    pub about: Option<i64>,
}

/// What to show of a table. Reading never changes anything.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    pub schema: Option<String>,
    pub table: String,
    pub conditions: Vec<Condition>,
    /// One matching condition is enough, instead of all of them.
    pub any: bool,
    /// Text to look for in every column.
    pub search: String,
    pub sort: Vec<Sort>,
    /// Only the rows with these keys.
    pub keys: Option<Vec<Vec<String>>>,
    pub offset: usize,
    /// At most `MAX_ROWS`.
    pub limit: usize,
    /// Whole values, however long.
    pub full: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Sort {
    pub field: String,
    #[serde(default)]
    pub down: bool,
}

impl Look {
    pub(crate) fn limit(&self) -> usize {
        self.limit.clamp(1, MAX_ROWS)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.keys.as_ref().is_some_and(|k| k.len() > MAX_ROWS) {
            return Err(Error::TooManyRows(MAX_ROWS));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub name: String,
    /// As the database calls it, for example `integer` or `objectId`.
    pub kind: String,
    /// Part of the primary key.
    pub key: bool,
    pub can_be_empty: bool,
    /// The database fills it in when it is left out of a new row.
    pub has_default: bool,
    /// Calculated by the database, so it can't be set.
    pub generated: bool,
    /// Text that may be of any length, where "" and empty are different.
    pub text: bool,
    /// Can be sorted and compared.
    pub ordered: bool,
    /// The only values it can have.
    pub choices: Vec<String>,
    /// The row in another table that this points to.
    pub points_to: Option<Target>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Target {
    pub schema: String,
    pub table: String,
    pub field: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cell {
    /// `None` when there is no value.
    pub text: Option<String>,
    /// Only the start is here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// The text is JSON, not a plain string. Only for MongoDB.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub json: bool,
}

impl Cell {
    pub(crate) fn new(text: Option<String>, json: bool, full: bool) -> Self {
        match text {
            Some(text) if !full && text.chars().nth(SHOWN).is_some() => {
                Self { text: Some(text.chars().take(SHOWN).collect()), cut: true, json }
            }
            text => Self { text, cut: false, json },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageRow {
    /// For [`crate::Filter::Keys`] and [`crate::Edit`]. Empty if the table has no key.
    pub key: Vec<String>,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub fields: Vec<Field>,
    pub rows: Vec<PageRow>,
    /// There are more rows after these.
    pub more: bool,
    /// Why rows of this table can't be changed here, if they can't.
    pub locked: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Count {
    pub rows: i64,
    /// Counting stopped, there are more.
    pub more: bool,
}

impl Count {
    pub(crate) fn new(rows: i64) -> Self {
        Self { rows: rows.min(MAX_COUNT), more: rows > MAX_COUNT }
    }
}
