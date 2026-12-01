//! Text files in the user's home folder: dotfiles, app configs, small files.
//!
//! Item value: `{ "path": "~/.gitconfig", "content": "..." }`. Paths must stay inside the home
//! folder. The previous content is kept in the Timeline, so files over [`MAX_SNAPSHOT`] are
//! refused rather than changed without a way back.

use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item};

use super::str_field;
use crate::{failed, verb, Applier, Result};

pub const MAX_SNAPSHOT: u64 = 8 * 1024 * 1024;

pub struct FileApplier {
    home: Option<PathBuf>,
}

impl FileApplier {
    pub fn new(home: Option<PathBuf>) -> Self {
        Self { home }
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
            && str_field(item, "content").is_some()
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let path = str_field(item, "path").unwrap_or("?");
        match action {
            Action::Remove => format!("remove {path}"),
            _ => {
                let len = str_field(item, "content").map_or(0, str::len);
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

    fn check(&self, _action: &Action, item: &Item) -> std::result::Result<(), String> {
        self.target(item).map(|_| ()).map_err(|e| e.to_string())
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
        let content =
            str_field(item, "content").ok_or_else(|| failed("file item has no content"))?;
        write_atomic(&self.target(item)?, content.as_bytes())
    }

    fn remove(&self, item: &Item) -> Result<()> {
        remove_if_present(&self.target(item)?)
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

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".slipstra-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
