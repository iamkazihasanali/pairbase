//! Reads just enough SQL to tell what kind of query it is.

use crate::{Error, Result};

/// The plain words of a query in lower case, and whether `(` follows. Text,
/// quoted names and comments are left out.
///
/// With `mysql`, by the rules of MySQL as Pairbase sets it up: `"` holds text,
/// `\` escapes, and `#` starts a comment.
pub(crate) fn words(sql: &str, mysql: bool) -> Result<Vec<(String, bool)>> {
    let text: Vec<char> = sql.chars().collect();
    let at = |i: usize| text.get(i).copied().unwrap_or('\0');
    let mut words: Vec<(String, bool)> = vec![];
    let mut i = 0;
    // Whether the last thing seen was a word.
    let mut fresh = false;
    while i < text.len() {
        let c = text[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '#' && mysql || c == '-' && at(i + 1) == '-' && (!mysql || at(i + 2) <= ' ') {
            while i < text.len() && text[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            // MySQL runs what is in comments like `/*! … */`.
            if mysql && (at(i + 2) == '!' || at(i + 2) == 'M' && at(i + 3) == '!') {
                return Err(Error::Acts("a comment that MySQL would run".into()));
            }
            i += 2;
            while i < text.len() && !(text[i] == '*' && at(i + 1) == '/') {
                i += 1;
            }
            i += 2;
        } else if matches!(c, '\'' | '"' | '`') || c == '[' && !mysql {
            let end = if c == '[' { ']' } else { c };
            i += 1;
            while i < text.len() && text[i] != end {
                i += if text[i] == '\\' && mysql && c != '`' { 2 } else { 1 };
            }
            i += 1;
            fresh = false;
        } else if c.is_alphanumeric() || matches!(c, '_' | '$' | '@') {
            let start = i;
            while i < text.len() && (text[i].is_alphanumeric() || matches!(text[i], '_' | '$' | '@')) {
                i += 1;
            }
            words.push((text[start..i].iter().collect::<String>().to_lowercase(), false));
            fresh = true;
        } else {
            if c == '('
                && fresh
                && let Some(last) = words.last_mut()
            {
                last.1 = true;
            }
            fresh = false;
            i += 1;
        }
    }
    Ok(words)
}

/// The query without the `;` at its end.
pub(crate) fn one_query(sql: &str) -> Result<&str> {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    if sql.is_empty() { Err(Error::BadChange("no query was given".into())) } else { Ok(sql) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words_outside_of_text() {
        let list = |sql: &str, mysql| -> Vec<String> {
            let words = words(sql, mysql).unwrap().into_iter();
            words.map(|(w, call)| if call { w + "(" } else { w }).collect()
        };
        assert_eq!(list("SELECT get_lock ('x', 1)", true), ["select", "get_lock(", "1"]);
        assert_eq!(list("select 'it''s outfile', `outfile` -- outfile\n, a", true), ["select", "a"]);
        assert_eq!(list(r"select 'a\' outfile', b", true), ["select", "b"]);
        assert_eq!(list("select \"outfile\" # outfile\n, b /* outfile */", true), ["select", "b"]);
        assert_eq!(list("select 1--1", true), ["select", "1", "1"]);
        assert_eq!(list(r"select 'a\', [drop], b", false), ["select", "b"]);
        assert!(words("select /*! 1 into outfile 'x' */", true).is_err());
        assert!(words("select /*M! 1 */", true).is_err());
        assert!(words("select /*! 1 */", false).is_ok());
    }
}
