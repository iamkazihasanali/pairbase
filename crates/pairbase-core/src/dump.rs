//! Writing tables down as SQL, so that they can be made again somewhere else.

use std::io::Write;

use serde::Serialize;

use crate::{Error, Result};

/// How long one table may take to be read, in seconds.
pub(crate) const SLOW: u32 = 1700;
/// Rows go into one `INSERT` up to this many, or this many bytes.
const ROWS: usize = 100;
const BYTES: usize = 500_000;

/// What a dump holds.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Dumped {
    pub tables: usize,
    pub rows: u64,
    /// What isn't in it, in words.
    pub left: Vec<String>,
}

/// What there is to know about a table or a whole database.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct About {
    pub facts: Vec<(String, String)>,
    /// The SQL that makes the table.
    pub sql: Option<String>,
    /// These are only for a table.
    pub columns: Vec<ColumnInfo>,
    pub indexes: Vec<IndexInfo>,
    pub links: Vec<Link>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ColumnInfo {
    pub name: String,
    pub kind: String,
    /// Part of the primary key.
    pub key: bool,
    pub can_be_empty: bool,
    pub default: Option<String>,
    /// How the database calculates it. Empty when it doesn't say how.
    pub computed: Option<String>,
    /// The database numbers new rows with it.
    pub counts: bool,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IndexInfo {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    /// Which rows are in it, if not all are. Empty when the database doesn't say which.
    pub only: Option<String>,
}

/// A foreign key, seen from one of its two tables.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    /// What the database calls it. SQLite doesn't tell.
    pub name: Option<String>,
    /// The other table points to this one.
    pub incoming: bool,
    /// Of the other table. Empty when there is only one, or it is the same database.
    pub schema: String,
    pub table: String,
    /// The columns of this table, and the ones of the other table they go with.
    pub columns: Vec<String>,
    pub theirs: Vec<String>,
}

impl About {
    pub(crate) fn add(&mut self, name: &str, value: Option<String>) {
        self.facts.extend(value.filter(|v| !v.is_empty()).map(|v| (name.to_owned(), v)));
    }
}

/// Where the SQL goes.
pub(crate) struct Out {
    /// Without one, it is kept in `text`.
    file: Option<Box<dyn Write + Send>>,
    pub text: String,
    /// `INSERT INTO … VALUES`, for the rows that follow.
    head: String,
    batch: String,
    held: usize,
    pub done: Dumped,
}

impl Out {
    pub fn new(file: Option<Box<dyn Write + Send>>) -> Self {
        Self {
            file,
            text: String::new(),
            head: String::new(),
            batch: String::new(),
            held: 0,
            done: Dumped::default(),
        }
    }

    /// Whether rows are wanted too, and not only how the tables are made.
    pub fn with_rows(&self) -> bool {
        self.file.is_some()
    }

    pub fn put(&mut self, text: &str) -> Result<()> {
        match &mut self.file {
            Some(file) => file
                .write_all(text.as_bytes())
                .map_err(|e| Error::Database(format!("the file can't be written: {e}"))),
            None => {
                self.text += text;
                Ok(())
            }
        }
    }

    /// One statement, on lines of its own.
    pub fn say(&mut self, sql: &str) -> Result<()> {
        self.put(sql.trim_end().trim_end_matches(';'))?;
        self.put(";\n")
    }

    /// Like `say`, for SQL that may end in a comment or in `END`.
    pub fn say_whole(&mut self, sql: &str) -> Result<()> {
        self.put(sql.trim_end())?;
        self.put("\n;\n")
    }

    pub fn rows_of(&mut self, head: String) {
        self.head = head;
    }

    /// One row, as `(1, 'a')`.
    pub fn row(&mut self, row: &str) -> Result<()> {
        self.batch += if self.held == 0 { &self.head } else { ",\n" };
        self.batch += row;
        self.held += 1;
        self.done.rows += 1;
        if self.held >= ROWS || self.batch.len() > BYTES { self.end_rows() } else { Ok(()) }
    }

    pub fn end_rows(&mut self) -> Result<()> {
        if self.held > 0 {
            let batch = std::mem::take(&mut self.batch) + ";\n";
            self.held = 0;
            self.put(&batch)?;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<Dumped> {
        if let Some(file) = &mut self.file {
            file.flush().map_err(|e| Error::Database(format!("the file can't be written: {e}")))?;
        }
        Ok(self.done)
    }
}

pub(crate) fn size(bytes: i64) -> String {
    #[expect(clippy::cast_precision_loss)]
    let mut n = bytes as f64;
    for unit in ["bytes", "KB", "MB", "GB"] {
        if n < 1024.0 {
            return if unit == "bytes" { format!("{bytes} bytes") } else { format!("{n:.1} {unit}") };
        }
        n /= 1024.0;
    }
    format!("{n:.1} TB")
}
