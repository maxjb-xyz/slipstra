//! Files in the user's home folder: dotfiles, app configs, small files.
//!
//! Item value, for text up to [`INLINE_MAX`]: `{ "path": "~/.gitconfig", "content": "..." }`.
//! Bigger or binary files keep their content outside the sync log, as encrypted chunks of up
//! to [`CHUNK_SIZE`] in R2: `{ "path": ..., "chunks": ["<blob id>", ...], "bytes": n }`. The
//! agent downloads the chunks into a local folder before applying; until then the step is
//! skipped and stays pending.
//!
//! Removing a file from the synced profile leaves it on disk; only undo takes away a file
//! Slipstra wrote. Paths must stay inside the home folder. The previous content is kept in the Timeline, so
//! files over [`MAX_SNAPSHOT`] are refused rather than changed without a way back.

use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item};

use super::str_field;
use crate::{failed, verb, Applier, Result};

pub const MAX_SNAPSHOT: u64 = 8 * 1024 * 1024;
/// Text up to this size stays inside the item; anything bigger goes to R2 in chunks.
pub const INLINE_MAX: usize = 64 * 1024;
pub const CHUNK_SIZE: usize = 4 * 1024 * 1024;
/// The R2 blob kind for file chunks.
pub const BLOB_KIND: &str = "file";

/// The chunk ids a file item needs, in order (for a folder, every file's).
pub fn chunk_ids(item: &Item) -> Vec<&str> {
    if item.id.starts_with(super::folder::PREFIX) {
        return super::folder::folder_chunk_ids(item);
    }
    item.value
        .get("chunks")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Whether `id` is safe to use as a file name for a cached chunk.
pub fn valid_chunk_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub struct FileApplier {
    home: Option<PathBuf>,
    /// Where downloaded chunks are kept, named by blob id.
    chunks: Option<PathBuf>,
}

impl FileApplier {
    pub fn new(home: Option<PathBuf>) -> Self {
        Self { home, chunks: None }
    }

    pub fn with_chunks(mut self, dir: PathBuf) -> Self {
        self.chunks = Some(dir);
        self
    }

    /// The file's bytes: inline text, or its chunks from the local folder.
    pub fn content(&self, item: &Item) -> std::result::Result<Vec<u8>, String> {
        let bytes = self.raw_content(item)?;
        // Home folder paths come back as this computer's (slipstra_core::template).
        if item.value.get("template").and_then(Value::as_bool) == Some(true) {
            if let (Some(home), Ok(text)) = (&self.home, std::str::from_utf8(&bytes)) {
                let home = home.to_string_lossy();
                return Ok(slipstra_core::template::render(text, &home).into_bytes());
            }
        }
        Ok(bytes)
    }

    fn raw_content(&self, item: &Item) -> std::result::Result<Vec<u8>, String> {
        if let Some(text) = str_field(item, "content") {
            return Ok(text.as_bytes().to_vec());
        }
        let ids = chunk_ids(item);
        if ids.is_empty() && item.value.get("chunks").is_none() {
            return Err("file item has no content".into());
        }
        let dir = self
            .chunks
            .as_ref()
            .ok_or("no folder for downloaded files")?;
        let mut out = Vec::new();
        for id in ids {
            if !valid_chunk_id(id) {
                return Err(format!("bad chunk id {id}"));
            }
            match std::fs::read(dir.join(id)) {
                Ok(b) => out.extend_from_slice(&b),
                Err(_) => return Err("waiting to download this file".into()),
            }
        }
        let want = item.value.get("bytes").and_then(Value::as_u64);
        if want.is_some_and(|n| n != out.len() as u64) {
            return Err("the downloaded file is the wrong size".into());
        }
        Ok(out)
    }

    fn size(item: &Item) -> u64 {
        str_field(item, "content")
            .map(|c| c.len() as u64)
            .or_else(|| item.value.get("bytes").and_then(Value::as_u64))
            .unwrap_or(0)
    }

    /// Resolve `~/x` or a relative path against home. Anything that could leave home fails.
    pub fn resolve(&self, raw: &str) -> std::result::Result<PathBuf, String> {
        let home = self.home.as_ref().ok_or("no home folder")?;
        let rel = raw
            .strip_prefix("~/")
            .or_else(|| raw.strip_prefix("~\\"))
            .unwrap_or(raw);
        let rel = Path::new(rel);
        if rel.as_os_str().is_empty() {
            return Err("empty path".into());
        }
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(format!(
                "{raw} must be a plain path inside your home folder"
            ));
        }
        Ok(home.join(rel))
    }

    fn target(&self, item: &Item) -> Result<PathBuf> {
        let raw = str_field(item, "path").ok_or_else(|| failed("file item has no path"))?;
        self.resolve(raw).map_err(failed)
    }
}

impl Applier for FileApplier {
    fn name(&self) -> &'static str {
        "file"
    }

    fn handles(&self, item: &Item) -> bool {
        matches!(
            item.category,
            Category::File | Category::AppConfig | Category::Dev
        ) && str_field(item, "path").is_some()
            && (str_field(item, "content").is_some() || item.value.get("chunks").is_some())
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let path = str_field(item, "path").unwrap_or("?");
        match action {
            Action::Remove => format!("stop syncing {path} (left as it is)"),
            _ => {
                let len = Self::size(item);
                format!(
                    "{} {path} ({len} bytes)",
                    if *action == Action::Add {
                        "write"
                    } else {
                        verb(action)
                    }
                )
            }
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        self.target(item).map_err(|e| e.to_string())?;
        if *action == Action::Remove {
            return Ok(());
        }
        if Self::size(item) > MAX_SNAPSHOT {
            return Err("files over 8 MB don't sync yet".into());
        }
        self.content(item).map(drop)
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let path = self.target(item)?;
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => Err(failed(format!("{} is a folder", path.display()))),
            Ok(m) if m.len() > MAX_SNAPSHOT => Err(failed(format!(
                "{} is too large to keep a copy of, so Slipstra won't change it",
                path.display()
            ))),
            Ok(_) => {
                let bytes = std::fs::read(&path)?;
                Ok(json!({
                    "exists": true,
                    "contentBase64": base64::engine::general_purpose::STANDARD.encode(bytes),
                }))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({ "exists": false })),
            Err(e) => Err(e.into()),
        }
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let content = self.content(item).map_err(failed)?;
        write_atomic(&self.target(item)?, &content)
    }

    /// Stopping a file's sync leaves the file as it is, like every other kind of item.
    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let path = self.target(item)?;
        if before.get("exists").and_then(Value::as_bool) == Some(true) {
            let b64 = before
                .get("contentBase64")
                .and_then(Value::as_str)
                .ok_or_else(|| failed("snapshot has no content"))?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| failed(format!("snapshot is damaged: {e}")))?;
            write_atomic(&path, &bytes)
        } else {
            remove_if_present(&path)
        }
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".slipstra-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub(crate) fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
