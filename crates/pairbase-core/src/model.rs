use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Cell, Error, Result, mongo};

/// The most rows one change may touch.
pub const MAX_ROWS: usize = 10_000;

/// A change someone wants to make. It is data rather than SQL text, so a
/// value can never turn into a command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Schema for PostgreSQL (`public` when empty). Unused for the others.
    #[serde(default)]
    pub schema: Option<String>,
    /// Table or collection.
    pub table: String,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Update {
        filter: Filter,
        set: BTreeMap<String, Value>,
    },
    Delete {
        filter: Filter,
    },
    Insert {
        rows: Vec<BTreeMap<String, Value>>,
    },
    /// Different new values for different rows, saved together.
    Edit {
        rows: Vec<Edit>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// As in [`RowChange::key`].
    pub key: Vec<String>,
    pub set: BTreeMap<String, Value>,
}

impl Action {
    /// The columns someone asked to change in this row.
    pub(crate) fn asked(&self, key: &[String]) -> BTreeSet<&str> {
        match self {
            Self::Update { set, .. } => set.keys().map(String::as_str).collect(),
            Self::Edit { rows } => {
                rows.iter().filter(|r| r.key == key).flat_map(|r| r.set.keys()).map(String::as_str).collect()
            }
            _ => BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    /// Every condition must hold.
    Where(Vec<Condition>),
    /// The rows with these keys, as in [`RowChange::key`].
    Keys(Vec<Vec<String>>),
    /// Every row, on purpose.
    AllRows,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Condition {
    pub field: String,
    pub is: Test,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    Equal(Value),
    NotEqual(Value),
    Less(Value),
    LessOrEqual(Value),
    Greater(Value),
    GreaterOrEqual(Value),
    /// Has this text somewhere in it, in capitals or not.
    Contains(String),
    Empty,
    NotEmpty,
}

/// One row or document, stored so that it can be put back exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Image {
    /// The text form of each column in PostgreSQL or MySQL, which reads back losslessly.
    Row(BTreeMap<String, Option<String>>),
    /// SQLite's values, each with its own type: there, a column can mix them.
    Stored(BTreeMap<String, Stored>),
    /// The document's BSON bytes in hex: field order and number types survive.
    Document(String),
}

/// One value the way SQLite holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stored {
    Null,
    Int(i64),
    /// The shortest text that reads back as the same number. JSON has no infinity.
    Real(String),
    Text(String),
    /// In hex.
    Blob(String),
}

impl Stored {
    /// For showing to a person.
    pub(crate) fn text(&self) -> Option<String> {
        match self {
            Self::Null => None,
            Self::Int(n) => Some(n.to_string()),
            Self::Real(t) | Self::Text(t) => Some(t.clone()),
            Self::Blob(hex) => Some(format!("0x{hex}")),
        }
    }
}

impl Image {
    /// Every column or field with its whole value, for showing to a person.
    pub fn cells(&self) -> Result<Vec<(String, Cell)>> {
        match self {
            Self::Row(row) => {
                Ok(row.iter().map(|(name, v)| (name.clone(), Cell::new(v.clone(), false, true))).collect())
            }
            Self::Stored(row) => {
                Ok(row.iter().map(|(name, v)| (name.clone(), Cell::new(v.text(), false, true))).collect())
            }
            Self::Document(hex) => mongo::cells(hex),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowChange {
    /// Primary key values, or the `_id`. Empty for a row not inserted yet.
    pub key: Vec<String>,
    /// `None` when the row is being added.
    pub before: Option<Image>,
    /// `None` when the row is being deleted.
    pub after: Option<Image>,
}

/// What a change would do. Can only be made by [`crate::Database::preview`].
#[derive(Debug, Clone)]
pub struct Preview {
    pub(crate) source: String,
    pub(crate) via: Option<String>,
    pub(crate) by: Option<By>,
    pub(crate) change: Change,
    pub(crate) rows: Vec<RowChange>,
}

/// The AI tool that suggested a change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct By {
    /// The name the tool gave itself, so a label and not a proof.
    pub who: String,
    /// The reason it gave.
    pub why: String,
    /// It was saved under a standing permission, without asking this time.
    #[serde(default)]
    pub unasked: bool,
}

impl Preview {
    /// Remembers which connection this belongs to, for [`crate::Entry::via`].
    pub fn via(mut self, connection: impl Into<String>) -> Self {
        self.via = Some(connection.into());
        self
    }
    /// Remembers which AI tool suggested this, for [`crate::Entry::by`].
    pub fn by(mut self, by: By) -> Self {
        self.by = Some(by);
        self
    }
    pub fn change(&self) -> &Change {
        &self.change
    }
    pub fn rows(&self) -> &[RowChange] {
        &self.rows
    }
}

/// Which rows of a preview a person approved, by position.
#[derive(Debug, Clone)]
pub enum Approved {
    All,
    Only(Vec<usize>),
}

impl Approved {
    pub(crate) fn pick(&self, rows: &[RowChange]) -> Result<Vec<RowChange>> {
        match self {
            Self::All => Ok(rows.to_vec()),
            Self::Only(ids) => {
                let ids: BTreeSet<_> = ids.iter().collect();
                if ids.is_empty() {
                    return Err(Error::NothingToChange);
                }
                ids.into_iter().map(|i| rows.get(*i).cloned().ok_or(Error::NotInPreview)).collect()
            }
        }
    }
}

impl Change {
    pub(crate) fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::BadChange(m.into()));
        if self.table.is_empty() {
            return bad("no table was named");
        }
        match &self.action {
            Action::Update { set, .. } if set.is_empty() => return bad("no new values were given"),
            Action::Insert { rows } if rows.is_empty() => return bad("no rows were given"),
            Action::Insert { rows } if rows.len() > MAX_ROWS => {
                return Err(Error::TooManyRows(MAX_ROWS));
            }
            Action::Edit { rows } if rows.is_empty() || rows.iter().any(|r| r.set.is_empty()) => {
                return bad("no new values were given");
            }
            Action::Edit { rows } if rows.len() > MAX_ROWS => return Err(Error::TooManyRows(MAX_ROWS)),
            Action::Edit { rows }
                if rows.iter().map(|r| &r.key).collect::<BTreeSet<_>>().len() < rows.len() =>
            {
                return bad("the same row is in it twice");
            }
            _ => {}
        }
        match &self.action {
            Action::Update { filter: Filter::Keys(k), .. } | Action::Delete { filter: Filter::Keys(k) } => {
                match k.len() {
                    0 => Err(Error::NoFilter),
                    n if n > MAX_ROWS => Err(Error::TooManyRows(MAX_ROWS)),
                    _ => Ok(()),
                }
            }
            Action::Update { filter: Filter::Where(c), .. } | Action::Delete { filter: Filter::Where(c) }
                if c.is_empty() =>
            {
                Err(Error::NoFilter)
            }
            _ => Ok(()),
        }
    }
}

/// Returns a conflict listing every row whose current state isn't the expected one.
pub(crate) fn expect_unchanged<'a>(
    rows: impl IntoIterator<Item = (&'a RowChange, Option<&'a Image>, Option<&'a Image>)>,
) -> Result<()> {
    let changed: Vec<_> = rows
        .into_iter()
        .filter(|(_, expected, now)| expected != now)
        .map(|(row, ..)| row.key.clone())
        .collect();
    if changed.is_empty() { Ok(()) } else { Err(Error::Conflict(changed)) }
}

/// A value as the text a database reads.
pub(crate) fn text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// Bytes the way they are shown and typed, without the `0x` in front.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The bytes of `0x…`, if it is that.
pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))?;
    if text.len() % 2 != 0 || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}
