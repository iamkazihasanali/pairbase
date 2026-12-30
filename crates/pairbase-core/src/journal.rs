use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use aws_lc_rs::aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{By, Change, Error, Result, RowChange};

/// Where an entry stands. The `…ing` states are saved just before the database
/// commits, so a crash at the worst moment still leaves a usable record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Applying,
    Applied,
    Undoing,
    Undone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Uuid,
    /// Seconds since 1970.
    pub at: u64,
    pub source: String,
    /// Which of the caller's connections made the change, if it said so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// The AI tool that suggested it. `None` for a change the person made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    pub change: Change,
    pub rows: Vec<RowChange>,
    pub state: State,
    /// Columns the database itself altered during the change or its undo, such
    /// as an `updated_at` kept by a trigger. These may not go back exactly.
    pub also_changed: Vec<String>,
}

impl Entry {
    pub(crate) fn new(source: &str, via: Option<String>, change: Change, rows: Vec<RowChange>) -> Self {
        Self {
            id: Uuid::new_v4(),
            at: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            source: source.to_owned(),
            via,
            by: None,
            change,
            rows,
            state: State::Applying,
            also_changed: vec![],
        }
    }
}

/// Undo records on this computer, one file per change.
///
/// They hold copies of real rows, so only the current user may read them, and
/// with a key they are encrypted too.
#[derive(Clone)]
pub struct Journal {
    dir: PathBuf,
    key: Option<Arc<RandomizedNonceKey>>,
}

/// Marks an encrypted record. A plain one is JSON and starts with `{`.
const SEALED: &[u8] = b"PB1\0";
const NONCE: usize = 12;

/// A new random key for [`Journal::encrypted`].
pub fn new_key() -> Result<[u8; 32]> {
    let mut key = [0; 32];
    aws_lc_rs::rand::fill(&mut key).map_err(|_| io::Error::other("no random numbers"))?;
    Ok(key)
}

impl Journal {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self { dir, key: None })
    }

    /// Like `open`, but encrypts every record with this key. Records from
    /// before that can still be read, and are encrypted by the next `list`.
    pub fn encrypted(dir: impl Into<PathBuf>, key: &[u8; 32]) -> Result<Self> {
        let key = RandomizedNonceKey::new(&AES_256_GCM, key).map_err(|_| io::Error::other("a bad key"))?;
        Ok(Self { key: Some(Arc::new(key)), ..Self::open(dir)? })
    }

    /// Every recorded change, newest first, and how many records can't be
    /// read. One damaged record must not hide the others.
    pub fn list(&self) -> Result<(Vec<Entry>, usize)> {
        let mut entries = vec![];
        let mut damaged = 0;
        for file in fs::read_dir(&self.dir)? {
            let path = file?.path();
            if path.extension().is_some_and(|e| e == "json") {
                match self.read(&path) {
                    Ok((entry, sealed)) => {
                        if self.key.is_some() && !sealed {
                            self.save(&entry)?;
                        }
                        entries.push(entry);
                    }
                    Err(_) => damaged += 1,
                }
            }
        }
        entries.sort_by_key(|e: &Entry| std::cmp::Reverse(e.at));
        Ok((entries, damaged))
    }

    pub fn get(&self, id: Uuid) -> Result<Entry> {
        match self.read(&self.path(id)) {
            Err(Error::Journal(e)) if e.kind() == io::ErrorKind::NotFound => Err(Error::UnknownChange(id)),
            other => other.map(|(entry, _)| entry),
        }
    }

    /// Deletes one record for good. Its change can't be undone any more.
    pub fn erase(&self, id: Uuid) -> Result<()> {
        match fs::remove_file(self.path(id)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            done => Ok(done?),
        }
    }

    /// Deletes all records for good, including those that can't be read.
    pub fn erase_all(&self) -> Result<()> {
        for file in fs::read_dir(&self.dir)? {
            let path = file?.path();
            if path.extension().is_some_and(|e| e == "json" || e == "tmp") {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    /// Replaces the entry in one step, so a crash leaves the old or the new one.
    pub(crate) fn save(&self, entry: &Entry) -> Result<()> {
        let tmp = self.dir.join(format!("{}.tmp", entry.id));
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut text = serde_json::to_vec(entry).map_err(io::Error::from)?;
        if let Some(key) = &self.key {
            // The id is checked too, so one record can't pass for another.
            let nonce = key
                .seal_in_place_append_tag(Aad::from(entry.id.as_bytes()), &mut text)
                .map_err(|_| io::Error::other("it could not be encrypted"))?;
            text = [SEALED, nonce.as_ref(), &text].concat();
        }
        let mut file = options.open(&tmp)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(&tmp, self.path(entry.id))?;
        #[cfg(unix)]
        File::open(&self.dir)?.sync_all()?;
        Ok(())
    }

    /// Records the state after the database has already committed.
    pub(crate) fn settle(&self, entry: &mut Entry, state: State) -> Result<()> {
        entry.state = state;
        self.save(entry).map_err(|e| Error::RecordNotUpdated(e.to_string()))
    }

    /// Forgets a change that never reached the database.
    pub(crate) fn discard(&self, id: Uuid) {
        let _ = fs::remove_file(self.path(id));
    }

    fn path(&self, id: Uuid) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// A record, and whether it was encrypted.
    fn read(&self, path: &Path) -> Result<(Entry, bool)> {
        let unreadable = || io::Error::new(io::ErrorKind::InvalidData, "the record can't be read");
        let text = fs::read(path)?;
        let Some(sealed) = text.strip_prefix(SEALED) else {
            return Ok((serde_json::from_slice(&text).map_err(io::Error::from)?, false));
        };
        let id = path.file_stem().and_then(|n| n.to_str()).and_then(|n| Uuid::parse_str(n).ok());
        let (Some(id), Some(key), Some((nonce, sealed))) =
            (id, &self.key, sealed.split_first_chunk::<NONCE>())
        else {
            return Err(unreadable().into());
        };
        let mut text = sealed.to_vec();
        let text = key
            .open_in_place(Nonce::assume_unique_for_key(*nonce), Aad::from(id.as_bytes()), &mut text)
            .map_err(|_| unreadable())?;
        Ok((serde_json::from_slice(text).map_err(io::Error::from)?, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypts_old_records_and_refuses_altered_ones() {
        let dir = tempfile::tempdir().unwrap();
        let change = serde_json::from_value(serde_json::json!({
            "table": "secret", "action": "delete", "filter": "all_rows"
        }));
        let entry = Entry::new("db", None, change.unwrap(), vec![]);
        let file = dir.path().join(format!("{}.json", entry.id));
        Journal::open(dir.path()).unwrap().save(&entry).unwrap();
        assert!(fs::read_to_string(&file).unwrap().contains("secret"));

        let key = new_key().unwrap();
        let journal = Journal::encrypted(dir.path(), &key).unwrap();
        assert_eq!(journal.get(entry.id).unwrap(), entry);
        assert_eq!(journal.list().unwrap(), (vec![entry.clone()], 0));
        let sealed = fs::read(&file).unwrap();
        assert!(sealed.starts_with(SEALED));
        assert_eq!(Journal::encrypted(dir.path(), &key).unwrap().get(entry.id).unwrap(), entry);

        // Another key, no key, another record's name, and a changed byte.
        for journal in [Journal::encrypted(dir.path(), &new_key().unwrap()), Journal::open(dir.path())] {
            assert_eq!(journal.unwrap().list().unwrap(), (vec![], 1));
        }
        let other = Uuid::new_v4();
        fs::copy(&file, dir.path().join(format!("{other}.json"))).unwrap();
        assert!(journal.get(other).is_err());
        let mut altered = sealed.clone();
        altered[20] ^= 1;
        fs::write(&file, altered).unwrap();
        assert!(journal.get(entry.id).is_err());
        journal.erase(entry.id).unwrap();
        assert!(matches!(journal.get(entry.id), Err(Error::UnknownChange(_))));
    }
}
