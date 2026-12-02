//! The Timeline: every apply, rollback and undo, with the snapshots needed to reverse it.
//!
//! Stored as plain JSON under the agent's data folder:
//! `timeline/<entry id>.json` per entry and `applied.json` for the items Slipstra has applied
//! on this computer. Writes go to a temporary file first and are renamed into place.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use slipstra_core::plan::Action;
use slipstra_core::Item;

use crate::{ApplyError, Result};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EntryKind {
    Applied,
    /// A step failed; every step already done was restored.
    RolledBack {
        error: String,
    },
    Undo,
    /// An undo where at least one snapshot couldn't be restored.
    UndoIncomplete {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Skipped {
        reason: String,
    },
    Failed {
        error: String,
    },
    /// An earlier step failed, so this one never ran.
    NotRun,
    Restored,
    RestoreFailed {
        error: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepRecord {
    pub item: Item,
    pub action: Action,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applier: Option<String>,
    /// What the applier captured before the step ran.
    pub before: Value,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Sorts by time: `<unix millis>-<random>`.
    pub id: String,
    pub at_millis: u64,
    #[serde(flatten)]
    pub kind: EntryKind,
    /// What started it: `cli`, `desktop`, `sync`, `undo`.
    pub source: String,
    pub steps: Vec<StepRecord>,
    /// The applied state before this entry, restored by undo.
    pub applied_before: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_by: Option<String>,
}

impl Entry {
    pub fn new(
        at_millis: u64,
        kind: EntryKind,
        source: &str,
        steps: Vec<StepRecord>,
        applied_before: Vec<Item>,
        undoes: Option<String>,
    ) -> Self {
        let rand = uuid::Uuid::new_v4().simple().to_string();
        Self {
            id: format!("{at_millis:013}-{}", &rand[..8]),
            at_millis,
            kind,
            source: source.into(),
            steps,
            applied_before,
            undoes,
            undone_by: None,
        }
    }
}

pub struct Timeline {
    dir: PathBuf,
}

impl Timeline {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(dir.join("timeline"))?;
        Ok(Self { dir })
    }

    fn entry_path(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(ApplyError::NotFound(id.into()));
        }
        Ok(self.dir.join("timeline").join(format!("{id}.json")))
    }

    /// Items Slipstra has applied on this computer.
    pub fn applied(&self) -> Result<Vec<Item>> {
        match std::fs::read(self.dir.join("applied.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn get(&self, id: &str) -> Result<Entry> {
        match std::fs::read(self.entry_path(id)?) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(ApplyError::NotFound(id.into()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// All entries, newest first.
    pub fn list(&self) -> Result<Vec<Entry>> {
        let mut ids: Vec<String> = std::fs::read_dir(self.dir.join("timeline"))?
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_suffix(".json")
                    .map(String::from)
            })
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids.iter().map(|id| self.get(id)).collect()
    }

    /// A timestamp for a new entry, later than every existing one so ids sort in order even
    /// within one millisecond or after the clock steps back.
    pub fn next_at(&self) -> Result<u64> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let last = self.list()?.first().map_or(0, |e| e.at_millis);
        Ok(now.max(last + 1))
    }

    /// The newest applied entry that hasn't been undone.
    pub fn latest_undoable(&self) -> Result<Option<Entry>> {
        Ok(self
            .list()?
            .into_iter()
            .find(|e| e.kind == EntryKind::Applied && e.undone_by.is_none()))
    }

    pub(crate) fn record(&self, entry: &Entry, applied_after: Vec<Item>) -> Result<()> {
        write_json(&self.entry_path(&entry.id)?, entry)?;
        write_json(&self.dir.join("applied.json"), &applied_after)
    }

    /// Replace the applied state without a Timeline entry.
    pub(crate) fn set_applied(&self, applied: Vec<Item>) -> Result<()> {
        write_json(&self.dir.join("applied.json"), &applied)
    }

    pub(crate) fn record_undo(
        &self,
        entry: &Entry,
        target: &Entry,
        applied_after: Vec<Item>,
    ) -> Result<()> {
        write_json(&self.entry_path(&entry.id)?, entry)?;
        let mut target = target.clone();
        target.undone_by = Some(entry.id.clone());
        write_json(&self.entry_path(&target.id)?, &target)?;
        write_json(&self.dir.join("applied.json"), &applied_after)
    }
}

/// Write JSON next to `path`, then rename it over `path`.
pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
