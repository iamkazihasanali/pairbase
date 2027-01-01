//! Making tables and links, and changing how a table is built.
//!
//! This can't be undone the way changed rows can. So it always happens in two
//! steps: first the exact SQL is worked out and shown, and then only that runs.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// One change to a table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "do", deny_unknown_fields)]
pub enum Alter {
    /// Makes the table. There must not be one with its name yet.
    CreateTable {
        columns: Vec<NewColumn>,
    },
    /// A foreign key from columns that are already there.
    AddLink {
        columns: Vec<String>,
        to: LinkTo,
    },
    RenameTable {
        to: String,
    },
    AddColumn {
        name: String,
        /// The type, in the words of the database.
        kind: String,
        #[serde(default)]
        required: bool,
        /// As SQL, like `0` or `'new'`.
        #[serde(default)]
        default: Option<String>,
        #[serde(default)]
        to: Option<LinkTo>,
    },
    /// What isn't given stays as it is.
    ChangeColumn {
        column: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        required: Option<bool>,
        /// Empty takes the default away.
        #[serde(default)]
        default: Option<String>,
    },
    DropColumn {
        column: String,
    },
    AddIndex {
        name: String,
        columns: Vec<String>,
        #[serde(default)]
        unique: bool,
    },
    DropIndex {
        name: String,
    },
    DropLink {
        name: String,
    },
}

/// One change of several, and the table it is for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    pub change: Alter,
}

/// Whether an earlier step makes the table of step `i`, so it isn't there yet.
pub(crate) fn made_before(steps: &[Step], i: usize) -> bool {
    let (schema, table) = (&steps[i].schema, &steps[i].table);
    steps[..i]
        .iter()
        .any(|s| matches!(s.change, Alter::CreateTable { .. }) && (&s.schema, &s.table) == (schema, table))
}

/// What became of several changes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Built {
    pub sql: Vec<String>,
    /// How many of these ran. None did if nothing was approved.
    pub done: usize,
    /// Why the next one didn't. Only MySQL and MariaDB keep those before it.
    pub why: Option<String>,
}

/// A column of a table that is being made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewColumn {
    pub name: String,
    /// The type, in the words of the database.
    pub kind: String,
    /// Part of the primary key.
    #[serde(default)]
    pub key: bool,
    /// The database numbers new rows with it.
    #[serde(default)]
    pub counts: bool,
    #[serde(default)]
    pub required: bool,
    /// As SQL, like `0` or `'new'`.
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub to: Option<LinkTo>,
}

/// Where a foreign key points to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkTo {
    /// Only for PostgreSQL. `public` if it is left out.
    #[serde(default)]
    pub schema: Option<String>,
    pub table: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub on_delete: OnDelete,
}

/// What happens to a row when the one it points to is deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnDelete {
    /// The other row can't be deleted.
    #[default]
    Refuse,
    /// This one is deleted too.
    Delete,
    /// It stays, and the link becomes empty.
    Empty,
}

impl LinkTo {
    fn check(&self, columns: usize) -> Result<()> {
        named(&self.table, "the table it links to")?;
        if columns == 0 || columns != self.columns.len() {
            return Err(Error::BadChange("a link needs the same number of columns on both sides".into()));
        }
        self.columns.iter().try_for_each(|c| named(c, "the column it links to"))
    }

    /// `at` is the other table, already in quotes.
    pub(crate) fn sql(&self, at: &str, quote: fn(&str) -> String) -> String {
        let end = match self.on_delete {
            OnDelete::Refuse => "",
            OnDelete::Delete => " ON DELETE CASCADE",
            OnDelete::Empty => " ON DELETE SET NULL",
        };
        format!("REFERENCES {at} ({}){end}", list(&self.columns, quote))
    }
}

pub(crate) fn list(names: &[String], quote: fn(&str) -> String) -> String {
    names.iter().map(|n| quote(n)).collect::<Vec<_>>().join(", ")
}

/// The whole `CREATE TABLE`. `counts` is how the database says that it numbers
/// a column, and `place` puts the name of a linked table in quotes.
pub(crate) fn create_table(
    at: &str,
    columns: &[NewColumn],
    counts: &str,
    quote: fn(&str) -> String,
    place: impl Fn(&LinkTo) -> String,
) -> String {
    let mut lines: Vec<_> = columns
        .iter()
        .map(|c| {
            let kind = if c.counts { format!("{}{counts}", c.kind.trim()) } else { c.kind.clone() };
            // SQLite would allow empty values in a key.
            new_column(&quote(&c.name), &kind, c.required || c.key, c.default.as_deref())
        })
        .collect();
    let key: Vec<_> = columns.iter().filter(|c| c.key).map(|c| c.name.clone()).collect();
    if !key.is_empty() {
        lines.push(format!("PRIMARY KEY ({})", list(&key, quote)));
    }
    // Not next to the column, because MySQL ignores it there.
    lines.extend(columns.iter().filter_map(|c| {
        c.to.as_ref().map(|to| format!("FOREIGN KEY ({}) {}", quote(&c.name), to.sql(&place(to), quote)))
    }));
    format!("CREATE TABLE {at} (\n  {}\n)", lines.join(",\n  "))
}

/// The primary key is an index too, but deleting it changes what a row is.
pub(crate) fn is_key(table: &str) -> Error {
    Error::Unsupported(table.to_owned(), "its primary key can't be deleted".into())
}

pub(crate) fn taken(table: &str) -> Error {
    Error::BadChange(format!("there is already something called “{table}”"))
}

fn named(name: &str, what: &str) -> Result<()> {
    match name.trim() {
        "" => Err(Error::BadChange(format!("{what} has no name"))),
        _ if name.contains('\0') => Err(Error::BadChange(format!("{what} has a name that can't be used"))),
        _ => Ok(()),
    }
}

impl Alter {
    pub(crate) fn check(&self, table: &str) -> Result<()> {
        let part = |text: &Option<String>| match text.as_deref().map(str::trim) {
            None | Some("") => Ok(()),
            Some(text) => one_part(text, "the default"),
        };
        match self {
            Self::RenameTable { to } => named(to, "the table"),
            Self::CreateTable { columns } => {
                named(table, "the table")?;
                if columns.is_empty() {
                    return Err(Error::BadChange("a table needs at least one column".into()));
                }
                for c in columns {
                    named(&c.name, "a column")?;
                    let about = |what: &str| format!("the {what} of “{}”", c.name);
                    one_part(&c.kind, &about("type"))?;
                    let default = c.default.as_deref().map(str::trim).filter(|d| !d.is_empty());
                    default.map_or(Ok(()), |d| one_part(d, &about("default")))?;
                    if c.counts && (!c.key || default.is_some()) {
                        let why = "only a primary key without a default can be numbered automatically";
                        return Err(Error::BadChange(why.into()));
                    }
                    c.to.as_ref().map_or(Ok(()), |to| to.check(1))?;
                }
                Ok(())
            }
            Self::AddLink { columns, to } => {
                columns.iter().try_for_each(|c| named(c, "the column"))?;
                to.check(columns.len())
            }
            Self::AddColumn { name, kind, default, to, .. } => {
                named(name, "the column")?;
                one_part(kind, "the type")?;
                to.as_ref().map_or(Ok(()), |to| to.check(1))?;
                part(default)
            }
            Self::ChangeColumn { column, name, kind, required, default } => {
                named(column, "the column")?;
                if name.is_none() && kind.is_none() && required.is_none() && default.is_none() {
                    return Err(Error::NothingToChange);
                }
                name.as_ref().map_or(Ok(()), |n| named(n, "the column"))?;
                kind.as_ref().map_or(Ok(()), |k| one_part(k, "the type"))?;
                part(default)
            }
            Self::DropColumn { column } => named(column, "the column"),
            Self::AddIndex { name, columns, .. } => {
                named(name, "the index")?;
                if columns.is_empty() {
                    return Err(Error::BadChange("no column was chosen for the index".into()));
                }
                columns.iter().try_for_each(|c| named(c, "the column"))
            }
            Self::DropIndex { name } => named(name, "the index"),
            Self::DropLink { name } => named(name, "the link"),
        }
    }
}

/// A type or a default is typed as SQL. It has to stay in its place, and can't
/// end the statement or add another action to it.
fn one_part(text: &str, what: &str) -> Result<()> {
    let bad = |why: &str| Err(Error::BadChange(format!("{what} {why}")));
    if text.trim().is_empty() {
        return bad("is missing");
    }
    let (mut open, mut quote, mut last) = (0usize, None, ' ');
    for c in text.chars() {
        match (quote, c) {
            // Databases disagree on what these mean.
            (_, '\\' | '\0' | '$') => return bad(&format!("can't have a {c:?} in it")),
            (Some(q), _) => {
                if c == q {
                    quote = None;
                }
            }
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, ';' | '#') => return bad(&format!("can't have a {c:?} in it")),
            (None, '-') if last == '-' => return bad("can't have a comment in it"),
            (None, '*') if last == '/' => return bad("can't have a comment in it"),
            (None, ',') if open == 0 => return bad("can't have a comma outside of brackets"),
            (None, '(') => open += 1,
            (None, ')') if open == 0 => return bad("has a bracket too many"),
            (None, ')') => open -= 1,
            _ => {}
        }
        last = c;
    }
    if quote.is_some() {
        return bad("has a quote that doesn't end");
    }
    if open > 0 { bad("has a bracket that doesn't end") } else { Ok(()) }
}

/// Only what was approved may run.
pub(crate) fn same(planned: &[String], approved: &[String]) -> Result<()> {
    if planned == approved {
        return Ok(());
    }
    Err(Error::BadChange("the table was changed by someone else in the meantime, so look at it again".into()))
}

/// How a new column is written down.
pub(crate) fn new_column(quoted: &str, kind: &str, required: bool, default: Option<&str>) -> String {
    let mut sql = format!("{quoted} {}", kind.trim());
    if let Some(value) = default.map(str::trim).filter(|v| !v.is_empty()) {
        sql += &format!(" DEFAULT {value}");
    }
    if required {
        sql += " NOT NULL";
    }
    sql
}

/// The parts of a column's definition, cut at spaces outside of quotes and brackets.
fn parts(text: &str) -> Vec<String> {
    let (mut all, mut now) = (vec![], String::new());
    let (mut open, mut quote, mut escaped) = (0usize, None, false);
    for c in text.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' && q != '`' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
        } else {
            match c {
                '\'' | '"' | '`' => quote = Some(c),
                '(' => open += 1,
                ')' => open = open.saturating_sub(1),
                ' ' if open == 0 => {
                    if !now.is_empty() {
                        all.push(std::mem::take(&mut now));
                    }
                    continue;
                }
                _ => {}
            }
        }
        now.push(c);
    }
    if !now.is_empty() {
        all.push(now);
    }
    all
}

/// MySQL replaces a whole column at once, and forgets what isn't repeated. So
/// this starts from how the server itself describes it, and only changes what
/// was asked for.
pub(crate) fn mysql_column(
    made_by: &str,
    quoted: &str,
    kind: Option<&str>,
    required: Option<bool>,
    default: Option<&str>,
) -> Option<String> {
    let start = format!("{quoted} ");
    let line = made_by.lines().skip(1).find_map(|l| l.trim_start().strip_prefix(&start))?;
    let mut rest = parts(line.strip_suffix(',').unwrap_or(line));
    let is =
        |rest: &[String], i: usize, word: &str| rest.get(i).is_some_and(|p| p.eq_ignore_ascii_case(word));
    if let Some(kind) = kind.map(str::trim) {
        let mut end = 1;
        while is(&rest, end, "unsigned") || is(&rest, end, "zerofill") || is(&rest, end, "precision") {
            end += 1;
        }
        let from = end;
        if is(&rest, end, "CHARACTER") && is(&rest, end + 1, "SET") {
            end += 3;
        }
        if is(&rest, end, "COLLATE") {
            end += 2;
        }
        let lower = kind.to_lowercase();
        let text = ["char", "varchar", "tinytext", "text", "mediumtext", "longtext", "enum", "set"]
            .contains(&lower.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or_default());
        // Text keeps its alphabet, unless a new one was given.
        let alphabet = if text && !lower.contains("character set") && !lower.contains("collate") {
            rest[from.min(rest.len())..end.min(rest.len())].to_vec()
        } else {
            vec![]
        };
        rest.splice(..end.min(rest.len()), std::iter::once(kind.to_owned()).chain(alphabet));
    }
    // Where the type and its alphabet end.
    let after = |rest: &[String]| {
        (1..rest.len())
            .find(|&i| {
                !["unsigned", "zerofill", "precision", "CHARACTER", "SET", "COLLATE"]
                    .iter()
                    .any(|w| is(rest, i, w))
                    && !is(rest, i - 1, "SET")
                    && !is(rest, i - 1, "COLLATE")
            })
            .unwrap_or(rest.len())
    };
    if let Some(required) = required {
        let mut i = 1;
        while i < rest.len() {
            if is(&rest, i, "NOT") && is(&rest, i + 1, "NULL")
                || required && is(&rest, i, "DEFAULT") && is(&rest, i + 1, "NULL")
            {
                rest.drain(i..i + 2);
            } else if is(&rest, i, "NULL") && !is(&rest, i - 1, "DEFAULT") {
                rest.remove(i);
            } else {
                i += 1;
            }
        }
        let at = after(&rest);
        rest.insert(at, if required { "NOT NULL" } else { "NULL" }.into());
    }
    if let Some(value) = default.map(str::trim) {
        if let Some(i) = (1..rest.len()).find(|&i| is(&rest, i, "DEFAULT")) {
            rest.drain(i..(i + 2).min(rest.len()));
        }
        if !value.is_empty() {
            let mut at = after(&rest);
            if is(&rest, at, "NOT") {
                at += 2;
            } else if is(&rest, at, "NULL") || is(&rest, at, "NOT NULL") {
                at += 1;
            }
            rest.insert(at, format!("DEFAULT {value}"));
        }
    }
    Some(rest.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_or_default_stays_in_its_place() {
        for good in [
            "int",
            "numeric(10, 2)",
            "enum('a','b;c')",
            "'it''s, fine -- really'",
            "now()",
            "\"my, type\"",
            "-1",
        ] {
            assert!(one_part(good, "it").is_ok(), "{good}");
        }
        for bad in [
            "",
            "  ",
            "int; DROP TABLE x",
            "int, DROP COLUMN y",
            "int -- x",
            "int /* x",
            "int # x",
            "'open",
            "(1",
            "1)",
            "'a\\'",
            "$$x$$",
        ] {
            assert!(one_part(bad, "it").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_mysql_column_keeps_what_was_not_asked_for() {
        let made = "CREATE TABLE `t` (\n  `id` int unsigned NOT NULL AUTO_INCREMENT,\n  \
            `name` varchar(20) CHARACTER SET latin1 COLLATE latin1_bin NOT NULL DEFAULT 'a, NOT NULL' COMMENT 'it''s (one',\n  \
            `at` timestamp NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,\n  `n` int DEFAULT NULL\n) ENGINE=InnoDB";
        let change =
            |name: &str, kind, required, default| mysql_column(made, name, kind, required, default).unwrap();
        assert_eq!(change("`id`", Some("bigint"), None, None), "bigint NOT NULL AUTO_INCREMENT");
        assert_eq!(
            change("`name`", Some("varchar(50)"), None, None),
            "varchar(50) CHARACTER SET latin1 COLLATE latin1_bin NOT NULL DEFAULT 'a, NOT NULL' COMMENT 'it''s (one'"
        );
        assert_eq!(
            change("`name`", None, Some(false), Some("")),
            "varchar(20) CHARACTER SET latin1 COLLATE latin1_bin NULL COMMENT 'it''s (one'"
        );
        assert_eq!(
            change("`name`", None, None, Some("'b'")),
            "varchar(20) CHARACTER SET latin1 COLLATE latin1_bin NOT NULL DEFAULT 'b' COMMENT 'it''s (one'"
        );
        assert_eq!(
            change("`at`", None, Some(true), None),
            "timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP"
        );
        assert_eq!(change("`n`", None, Some(true), None), "int NOT NULL");
        assert_eq!(change("`n`", None, Some(true), Some("0")), "int NOT NULL DEFAULT 0");
        assert_eq!(change("`n`", None, None, None), "int DEFAULT NULL");
        assert_eq!(mysql_column(made, "`no`", None, None, None), None);
    }
}
