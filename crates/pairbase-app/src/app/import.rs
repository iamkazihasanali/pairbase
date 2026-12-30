//! Reads rows from a CSV or JSON file, to be added to a table.

use std::collections::BTreeMap;

use pairbase_core::{Field, MAX_ROWS};
use serde_json::Value;

use super::{Problem, Result, problem};

type Row = BTreeMap<String, Value>;

/// A value of a CSV file. Without quotes, nothing means no value.
struct Item {
    text: String,
    quoted: bool,
}

fn too_many() -> Problem {
    problem(format!("the file has more than {MAX_ROWS} rows, which is the limit; split it into smaller ones"))
}

/// The rows of a file, for a table with these columns. With `documents`, for
/// a MongoDB collection, which takes any field.
pub(super) fn rows(bytes: &[u8], csv: bool, fields: &[Field], documents: bool) -> Result<Vec<Row>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| problem("the file isn't UTF-8 text; save it again as UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if csv && documents {
        return Err(problem("a CSV file doesn't say what type each value has; use a JSON file"));
    }
    let rows = if csv { from_csv(text, fields)? } else { from_json(text, fields, documents)? };
    if rows.is_empty() {
        return Err(problem("there are no rows in this file"));
    }
    Ok(rows)
}

/// The column of this name. Capitals only count if that is needed to tell two apart.
fn column<'a>(fields: &'a [Field], name: &str) -> Result<&'a Field> {
    let mut like = fields.iter().filter(|f| f.name.to_lowercase() == name.to_lowercase());
    fields
        .iter()
        .find(|f| f.name == name)
        .or_else(|| like.next().filter(|_| like.next().is_none()))
        .ok_or_else(|| problem(format!("the table has no column “{name}”, which is in the file")))
}

fn from_csv(text: &str, fields: &[Field]) -> Result<Vec<Row>> {
    let mut lines = lines(text, separator(text))?.into_iter();
    let head = lines.next().ok_or_else(|| problem("the file is empty"))?;
    let mut columns: Vec<&Field> = vec![];
    for name in &head {
        let field = column(fields, name.text.trim())?;
        if columns.iter().any(|c| c.name == field.name) {
            return Err(problem(format!("the column “{}” is in the file twice", field.name)));
        }
        columns.push(field);
    }
    let mut rows = vec![];
    for (i, line) in lines.enumerate() {
        if line.len() != columns.len() {
            return Err(problem(format!(
                "row {} has {} values, but the first line names {} columns",
                i + 1,
                line.len(),
                columns.len()
            )));
        }
        if rows.len() == MAX_ROWS {
            return Err(too_many());
        }
        let mut row = Row::new();
        for (field, item) in columns.iter().zip(line).filter(|(f, _)| !f.generated) {
            let value = if item.text.is_empty() && !(item.quoted && field.text) {
                // The database numbers such a row itself.
                if field.has_default && (field.key || !field.can_be_empty) {
                    continue;
                }
                Value::Null
            } else {
                item.text.into()
            };
            row.insert(field.name.clone(), value);
        }
        rows.push(row);
    }
    Ok(rows)
}

/// Whichever of the usual ones the first line has most of.
fn separator(text: &str) -> char {
    let mut inside = false;
    let mut seen = [(',', 0), (';', 0), ('\t', 0)];
    for c in text.chars() {
        match c {
            '"' => inside = !inside,
            '\n' if !inside => break,
            c if !inside => seen.iter_mut().filter(|(s, _)| *s == c).for_each(|(_, n)| *n += 1),
            _ => {}
        }
    }
    let most = seen.iter().map(|(_, n)| *n).max();
    seen.iter().find(|(_, n)| Some(*n) == most).map_or(',', |(s, _)| *s)
}

fn lines(text: &str, separator: char) -> Result<Vec<Vec<Item>>> {
    let mut all = vec![];
    let mut line = vec![];
    let mut item = Item { text: String::new(), quoted: false };
    let mut inside = false;
    let mut chars = text.chars().peekable();
    let next = |item: &mut Item| std::mem::replace(item, Item { text: String::new(), quoted: false });
    while let Some(c) = chars.next() {
        match c {
            '"' if inside && chars.peek() == Some(&'"') => {
                chars.next();
                item.text.push('"');
            }
            '"' if inside => inside = false,
            c if inside => item.text.push(c),
            '"' if item.text.is_empty() && !item.quoted => (inside, item.quoted) = (true, true),
            c if c == separator => line.push(next(&mut item)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                line.push(next(&mut item));
                all.push(std::mem::take(&mut line));
            }
            c => item.text.push(c),
        }
    }
    if inside {
        return Err(problem("the file ends in the middle of a value: a quotation mark is missing"));
    }
    if !line.is_empty() || !item.text.is_empty() || item.quoted {
        line.push(item);
        all.push(line);
    }
    // Empty lines, unless the table has one column and they are values.
    if all.first().is_some_and(|head| head.len() > 1) {
        all.retain(|l| l.len() > 1 || l.iter().any(|i| i.quoted || !i.text.is_empty()));
    } else {
        while all.last().is_some_and(|l| l.iter().all(|i| !i.quoted && i.text.is_empty())) {
            all.pop();
        }
    }
    Ok(all)
}

/// A list of objects, or one object after another.
fn from_json(text: &str, fields: &[Field], documents: bool) -> Result<Vec<Row>> {
    let mut rows = vec![];
    for value in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        let value = value.map_err(|e| problem(format!("this isn't valid JSON: {e}")))?;
        let list = if let Value::Array(list) = value { list } else { vec![value] };
        for value in list {
            let Value::Object(object) = value else {
                return Err(problem("the file has to be a list of objects, such as [{\"name\": \"Ada\"}]"));
            };
            if rows.len() == MAX_ROWS {
                return Err(too_many());
            }
            let mut row = Row::new();
            for (name, value) in object {
                if documents {
                    row.insert(name, value);
                    continue;
                }
                let field = column(fields, &name)?;
                let number = field.kind.starts_with("tinyint") || field.kind.starts_with("bit(1)");
                let value = match value {
                    Value::Bool(yes) if number => i32::from(yes).into(),
                    value => value,
                };
                if !field.generated {
                    row.insert(field.name.clone(), value);
                }
            }
            rows.push(row);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn field(name: &str, text: bool, key: bool) -> Field {
        Field {
            name: name.into(),
            kind: if text { "text" } else { "tinyint(1)" }.into(),
            key,
            can_be_empty: !key,
            has_default: key,
            generated: name == "sum",
            text,
            ordered: true,
            choices: vec![],
            points_to: None,
        }
    }

    fn read(text: &str, csv: bool) -> Result<Value> {
        let fields = [field("id", false, true), field("Name", true, false), field("sum", false, false)];
        rows(text.as_bytes(), csv, &fields, false).map(|r| json!(r))
    }

    #[test]
    fn reads_csv() {
        let rows = read("\u{feff}id,name,sum\r\n1,\"a \"\"b\"\",\nc\",9\r\n,\"\",\r\n\r\n3,,", true).unwrap();
        assert_eq!(
            rows,
            json!([{"id": "1", "Name": "a \"b\",\nc"}, {"Name": ""}, {"id": "3", "Name": null}])
        );
        assert_eq!(read("id;Name\n1;a,b", true).unwrap(), json!([{"id": "1", "Name": "a,b"}]));
        assert_eq!(
            read("Name\na\n\nb\n\n", true).unwrap(),
            json!([{"Name": "a"}, {"Name": null}, {"Name": "b"}])
        );
        for bad in ["", "id\n", "id,nope\n1,2", "id,id\n1,2", "id,Name\n1", "id,Name\n1,\"a", "id,ID\n1,2"] {
            assert!(read(bad, true).is_err(), "{bad}");
        }
        let long = "id\n".to_owned() + &"1\n".repeat(MAX_ROWS + 1);
        assert!(read(&long, true).unwrap_err().message.contains("limit"));
    }

    #[test]
    fn reads_json() {
        let both = json!([{"id": 1, "Name": "a"}, {"id": 0}]);
        assert_eq!(read(r#"[{"id": true, "name": "a", "sum": 3}, {"id": false}]"#, false).unwrap(), both);
        assert_eq!(read("{\"id\": 1, \"Name\": \"a\"}\n{\"id\": 0}\n", false).unwrap(), both);
        for bad in ["", "[]", "[1]", "{", r#"[{"nope": 1}]"#] {
            assert!(read(bad, false).is_err(), "{bad}");
        }
        let any = rows(br#"[{"x": {"$oid": "1"}}]"#, false, &[], true).unwrap();
        assert_eq!(json!(any), json!([{"x": {"$oid": "1"}}]));
        assert!(rows(b"x\n1", true, &[], true).is_err() && rows(b"\xff", true, &[], false).is_err());
    }
}
