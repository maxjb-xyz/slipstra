//! Folders the person picked to sync, like `~/Documents/Notes`. Item `folder:<path>`, value
//! `{ "path": "~/Documents/Notes", "from": "MacBook Pro", "source": "<device id>",
//! "files": [{ "rel": "ideas.md", "bytes": n, "sha256": "...", "chunks": [...] }] }`.
//!
//! The computer that shares a folder is its source: other computers get a copy at the same
//! place in their home folder, and the source sends a new list when files change there. Files
//! are only ever added or updated, never deleted. A file that was changed here since Slipstra
//! last wrote it is kept, and the incoming one is saved next to it as
//! `name (from MacBook Pro).ext`. Undo takes away the files the change added.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item};

use super::file::{remove_if_present, write_atomic, FileApplier};
use super::game_save::sha256_hex;
use super::str_field;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "folder:";

/// One file of a synced folder.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderFile {
    pub rel: String,
    pub bytes: u64,
    pub sha256: String,
    pub chunks: Vec<String>,
}

/// The files listed in a folder item.
pub fn files(item: &Item) -> Vec<FolderFile> {
    item.value
        .get("files")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    Some(FolderFile {
                        rel: f.get("rel")?.as_str()?.to_string(),
                        bytes: f.get("bytes").and_then(Value::as_u64).unwrap_or(0),
                        sha256: f.get("sha256")?.as_str()?.to_string(),
                        chunks: f
                            .get("chunks")
                            .and_then(Value::as_array)
                            .map(|c| {
                                c.iter()
                                    .filter_map(|x| x.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A path inside the folder that can't climb out of it.
pub fn valid_rel(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && !rel.contains('\\')
        && p.components().all(|c| matches!(c, Component::Normal(_)))
}

/// `notes/a.md` with "MacBook Pro" → `notes/a (from MacBook Pro).md`.
pub fn conflict_name(rel: &str, from: &str) -> String {
    let (dir, name) = match rel.rsplit_once('/') {
        Some((d, n)) => (format!("{d}/"), n),
        None => (String::new(), rel),
    };
    let from: String = from
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{dir}{stem} (from {from}).{ext}"),
        _ => format!("{dir}{name} (from {from})"),
    }
}

pub struct Folders {
    files: FileApplier,
    /// What Slipstra last wrote for each folder, to tell a file changed here from one it
    /// put there: `<dir>/<hash of item id>.json`, `{ rel: sha256 }`.
    ledger: Option<PathBuf>,
}

impl Folders {
    pub fn new(files: FileApplier, ledger: Option<PathBuf>) -> Self {
        Self { files, ledger }
    }

    fn root(&self, item: &Item) -> Result<PathBuf> {
        let path = str_field(item, "path")
            .filter(|p| p.starts_with("~/"))
            .ok_or_else(|| failed(format!("{} has no folder in the home folder", item.id)))?;
        self.files.resolve(path).map_err(failed)
    }

    fn target(&self, root: &Path, rel: &str) -> Result<PathBuf> {
        if !valid_rel(rel) {
            return Err(failed(format!("{rel} isn't a path inside the folder")));
        }
        Ok(root.join(rel))
    }

    fn content(&self, f: &FolderFile) -> std::result::Result<Vec<u8>, String> {
        // The chunks are read the way a single big file's are.
        let mut one = Item {
            id: String::new(),
            category: Category::File,
            scope: slipstra_core::Scope::Everywhere,
            version: slipstra_core::Hlc {
                millis: 0,
                counter: 0,
                node: String::new(),
            },
            base: None,
            deleted: false,
            excluded_on: vec![],
            children: None,
            value: Default::default(),
        };
        one.value.insert("chunks".into(), json!(f.chunks));
        one.value.insert("bytes".into(), json!(f.bytes));
        self.files.content(&one)
    }

    fn ledger_path(&self, item: &Item) -> Option<PathBuf> {
        let dir = self.ledger.as_ref()?;
        Some(dir.join(format!("{}.json", &sha256_hex(item.id.as_bytes())[..16])))
    }

    fn read_ledger(&self, item: &Item) -> BTreeMap<String, String> {
        self.ledger_path(item)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write_ledger(&self, item: &Item, ledger: &BTreeMap<String, String>) -> Result<()> {
        if let Some(p) = self.ledger_path(item) {
            write_atomic(&p, &serde_json::to_vec(ledger)?)?;
        }
        Ok(())
    }
}

fn file_sha(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| sha256_hex(&b))
}

impl Applier for Folders {
    fn name(&self) -> &'static str {
        "folder"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::File && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let path = str_field(item, "path").unwrap_or("a folder");
        let n = files(item).len();
        match action {
            Action::Remove => format!("stop syncing {path} (its files stay)"),
            _ => format!("copy {path} ({n} file{})", if n == 1 { "" } else { "s" }),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        let root = self.root(item).map_err(|e| e.to_string())?;
        if *action == Action::Remove {
            return Ok(());
        }
        for f in files(item) {
            self.target(&root, &f.rel).map_err(|e| e.to_string())?;
        }
        // Every chunk of a file that isn't here yet is downloaded first; until then the
        // step waits.
        let missing = files(item).iter().any(|f| {
            file_sha(&root.join(&f.rel)).as_deref() != Some(f.sha256.as_str())
                && self.content(f).is_err()
        });
        if missing {
            return Err("waiting to download this folder".into());
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let root = self.root(item)?;
        let missing: Vec<String> = files(item)
            .into_iter()
            .filter(|f| valid_rel(&f.rel) && !root.join(&f.rel).exists())
            .map(|f| f.rel)
            .collect();
        Ok(json!({ "missing": missing }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let root = self.root(item)?;
        let from = str_field(item, "from")
            .unwrap_or("another computer")
            .to_string();
        let mut ledger = self.read_ledger(item);
        for f in files(item) {
            let target = self.target(&root, &f.rel)?;
            let here = file_sha(&target);
            if here.as_deref() == Some(f.sha256.as_str()) {
                ledger.insert(f.rel.clone(), f.sha256.clone());
                continue;
            }
            let bytes = self.content(&f).map_err(failed)?;
            // Changed here since Slipstra wrote it (or never written by Slipstra): keep it.
            let ours = here.is_none() || ledger.get(&f.rel) == here.as_ref();
            if ours {
                write_atomic(&target, &bytes)?;
                ledger.insert(f.rel.clone(), f.sha256.clone());
            } else {
                let copy = self.target(&root, &conflict_name(&f.rel, &from))?;
                write_atomic(&copy, &bytes)?;
            }
        }
        self.write_ledger(item, &ledger)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let root = self.root(item)?;
        let mut ledger = self.read_ledger(item);
        let added = before
            .get("missing")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for rel in added.iter().filter_map(Value::as_str) {
            let target = self.target(&root, rel)?;
            // Only a file still as Slipstra left it goes away.
            if file_sha(&target).as_ref() == ledger.get(rel) {
                remove_if_present(&target)?;
                ledger.remove(rel);
            }
        }
        self.write_ledger(item, &ledger)
    }
}

/// Every chunk a folder item's files need.
pub fn folder_chunk_ids(item: &Item) -> Vec<&str> {
    item.value
        .get("files")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .flat_map(|f| {
                    f.get("chunks")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                })
                .collect()
        })
        .unwrap_or_default()
}
