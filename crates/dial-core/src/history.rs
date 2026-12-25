//! Change journal and file snapshots. Every write is recorded with its old
//! and new value, and the file is copied before it is touched, so any change
//! can be undone from the app or restored by hand.

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::fsutil;
use crate::nav::Ref;
use crate::tr;

const KEEP_SNAPSHOTS: usize = 500;
/// Only the end of a longer journal is read.
const MAX_JOURNAL: u64 = 16 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Nanoseconds since the epoch; unique per entry.
    pub id: u128,
    pub app: String,
    pub setting: String,
    /// The value before the change (None = the key did not exist).
    pub old: Option<Value>,
    /// The value after the change (None = the key was removed).
    pub new: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<PathBuf>,
    /// Set when this entry reverts an earlier one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_of: Option<u128>,
    /// Values of the other settings that this change overwrites.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bundle: Vec<(Ref, Option<Value>)>,
    /// Belongs to the change before it, which undoes both.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub part: bool,
}

/// Kept in memory and appended to disk. Reloaded when another process (the
/// CLI next to the window) has written to the journal.
#[derive(Debug)]
pub struct History {
    dir: PathBuf,
    entries: Vec<Entry>,
    /// Journal size when `entries` was last in sync.
    size: u64,
}

impl History {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        let mut h = History {
            dir: dir.into(),
            entries: Vec::new(),
            size: 0,
        };
        h.sync();
        h
    }

    fn journal(&self) -> PathBuf {
        self.dir.join("journal.jsonl")
    }

    fn snapshots(&self) -> PathBuf {
        self.dir.join("snapshots")
    }

    /// Picks up entries written by other processes.
    pub fn sync(&mut self) {
        let size = fs::metadata(self.journal()).map_or(0, |m| m.len());
        if size == self.size {
            return;
        }
        self.size = size;
        // One line cut by a power failure must not hide the others.
        self.entries = String::from_utf8_lossy(&self.tail().unwrap_or_default())
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
    }

    fn tail(&self) -> std::io::Result<Vec<u8>> {
        let mut out = Vec::new();
        if fs::metadata(self.journal())?.is_file() {
            let mut f = fs::File::open(self.journal())?;
            f.seek(SeekFrom::Start(self.size.saturating_sub(MAX_JOURNAL)))?;
            f.take(MAX_JOURNAL).read_to_end(&mut out)?;
        }
        Ok(out)
    }

    pub fn next_id() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }

    /// Copies `file` into the snapshot folder. Returns None if it doesn't exist yet.
    pub fn snapshot(&self, id: u128, file: &Path) -> Result<Option<PathBuf>> {
        if !file.exists() {
            return Ok(None);
        }
        let dir = self.snapshots();
        fsutil::private_dir(&dir).map_err(|e| Error::io(&dir, e))?;
        let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let dest = dir.join(format!("{id}-{name}"));
        if let Err(e) = fs::copy(file, &dest) {
            // Half a copy would look like a good one.
            let _ = fs::remove_file(&dest);
            return Err(Error::io(file, e));
        }
        self.prune();
        Ok(Some(dest))
    }

    /// On an error it is only known until the program ends.
    pub fn record(&mut self, entry: Entry) -> Result<()> {
        self.sync();
        let line = serde_json::to_string(&entry).expect("entry serializes") + "\n";
        self.entries.push(entry);
        let path = self.journal();
        self.append(&path, line).map_err(|e| Error::io(&path, e))
    }

    fn append(&mut self, path: &Path, mut line: String) -> std::io::Result<()> {
        fsutil::private_dir(&self.dir)?;
        if fs::metadata(path).is_ok_and(|m| !m.is_file()) {
            return Err(std::io::Error::other(tr!("no es un archivo normal")));
        }
        // Values can be private: only the user may read the journal.
        let mut f = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        let before = f.metadata()?.len();
        let mut last = [b'\n'];
        if before > 0 {
            f.seek(SeekFrom::End(-1))?;
            f.read_exact(&mut last)?;
        }
        if last != [b'\n'] {
            line.insert(0, '\n'); // the one before was cut
        }
        let done = f.write_all(line.as_bytes());
        if done.is_err() {
            let _ = f.set_len(before);
        }
        self.size = f.metadata()?.len();
        done
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn entry(&self, id: u128) -> Option<&Entry> {
        self.entries.iter().rev().find(|e| e.id == id)
    }

    /// The most recent change that is not an undo and was not undone yet.
    pub fn last_undoable(&self) -> Option<&Entry> {
        let undone: std::collections::HashSet<u128> = self.entries.iter().filter_map(|e| e.undo_of).collect();
        self.entries
            .iter()
            .rev()
            .find(|e| e.undo_of.is_none() && !e.part && !undone.contains(&e.id))
    }

    fn prune(&self) {
        let Ok(rd) = fs::read_dir(self.snapshots()) else {
            return;
        };
        let mut files: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        if files.len() <= KEEP_SNAPSHOTS {
            return;
        }
        // Names start with the nanosecond id, so lexical order is age order
        // for ids of equal length (true for any date after 2001).
        files.sort();
        for old in &files[..files.len() - KEEP_SNAPSHOTS] {
            let _ = fs::remove_file(old);
        }
    }
}
