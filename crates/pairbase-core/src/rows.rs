//! What the SQL databases have in common once rows have been read.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Entry, Error, Image, Result, RowChange, Stored};

/// A row's columns by name.
pub(crate) type Columns<V> = BTreeMap<String, V>;

/// The form in which a database's values are kept.
pub(crate) trait Held: Clone + PartialEq + Sized {
    fn is_empty(&self) -> bool;
    fn image(row: Columns<Self>) -> Image;
    fn row(image: &Image) -> Option<&Columns<Self>>;
}

impl Held for Option<String> {
    fn is_empty(&self) -> bool {
        self.is_none()
    }
    fn image(row: Columns<Self>) -> Image {
        Image::Row(row)
    }
    fn row(image: &Image) -> Option<&Columns<Self>> {
        if let Image::Row(row) = image { Some(row) } else { None }
    }
}

impl Held for Stored {
    fn is_empty(&self) -> bool {
        *self == Self::Null
    }
    fn image(row: Columns<Self>) -> Image {
        Image::Stored(row)
    }
    fn row(image: &Image) -> Option<&Columns<Self>> {
        if let Image::Stored(row) = image { Some(row) } else { None }
    }
}

pub(crate) fn row<V: Held>(image: &Option<Image>) -> Option<&Columns<V>> {
    image.as_ref().and_then(V::row)
}

/// The row with these new values, or `None` if it has them already.
pub(crate) fn edited<V: Held>(key: Vec<String>, before: Columns<V>, new: Columns<V>) -> Option<RowChange> {
    let mut after = before.clone();
    after.extend(new);
    (before != after).then(|| RowChange { key, before: Some(V::image(before)), after: Some(V::image(after)) })
}

/// The columns someone asked to change in any of the rows.
pub(crate) fn asked(entry: &Entry) -> Vec<&str> {
    let set: BTreeSet<&str> = entry.rows.iter().flat_map(|r| entry.change.action.asked(&r.key)).collect();
    set.into_iter().collect()
}

/// The columns that are different in any of the rows.
pub(crate) fn changed<'a, V: Held + 'a>(entry: &'a Entry) -> BTreeSet<&'a str> {
    let mut all = BTreeSet::new();
    for r in &entry.rows {
        if let (Some(before), Some(after)) = (row::<V>(&r.before), row::<V>(&r.after)) {
            all.extend(before.iter().filter(|(k, v)| after.get(*k) != Some(v)).map(|(k, _)| k.as_str()));
        }
    }
    all
}

/// Compares what is really stored after a change with what was approved, and
/// keeps it: the undo record must be the truth.
pub(crate) fn applied<V: Held>(entry: &mut Entry, stored: Vec<Option<Image>>) -> Result<()> {
    let mut also = BTreeSet::new();
    for (change, stored) in entry.rows.iter_mut().zip(stored) {
        match (row::<V>(&change.after), row::<V>(&stored)) {
            (None, None) => {}
            (Some(approved), Some(real)) => {
                let asked: BTreeSet<&str> = match &entry.change.action {
                    crate::Action::Insert { .. } => approved.keys().map(String::as_str).collect(),
                    action => action.asked(&change.key),
                };
                for (name, value) in real {
                    if approved.get(name) == Some(value) {
                        continue;
                    }
                    if asked.contains(name.as_str()) {
                        return Err(Error::ResultDiffers);
                    }
                    if change.before.is_some() {
                        also.insert(name.clone());
                    }
                }
            }
            _ => return Err(Error::ResultDiffers),
        }
        change.after = stored;
    }
    entry.also_changed = also.into_iter().collect();
    Ok(())
}

/// Checks that an undo really put everything back. Only columns the database
/// keeps by itself may differ.
pub(crate) fn undone<V: Held>(entry: &mut Entry, restored: &[Option<Image>]) -> Result<()> {
    let mut also = BTreeSet::new();
    for (change, now) in entry.rows.iter().zip(restored) {
        match (row::<V>(&change.before), row::<V>(now)) {
            (None, None) => {}
            (Some(before), Some(now)) => {
                for (name, value) in before.iter().filter(|(k, v)| now.get(*k) != Some(v)) {
                    let ours = entry.change.action.asked(&change.key).contains(name.as_str());
                    if ours || now.get(name).is_none_or(|now| now.is_empty() && !value.is_empty()) {
                        return Err(Error::ResultDiffers);
                    }
                    also.insert(name.clone());
                }
            }
            _ => return Err(Error::ResultDiffers),
        }
    }
    entry.also_changed = also.into_iter().collect();
    Ok(())
}
