//! Fonts the person installed. Item `font:<file name>`, value
//! `{ "file": "Inter.ttf", "chunks": [...], "bytes": n }` (the content travels as file chunks,
//! ADR 0006).
//!
//! Fonts go in the per-user font folder, so no admin rights are needed: `~/Library/Fonts` on
//! macOS, `~/.local/share/fonts` on Linux (then `fc-cache`), and
//! `%LOCALAPPDATA%\Microsoft\Windows\Fonts` on Windows, registered under `HKCU`. Removing
//! the item leaves the font installed; undo takes away a font Slipstra added.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use super::file::{remove_if_present, write_atomic, FileApplier};
use super::str_field;
use crate::shell::Shell;
use crate::{failed, Applier, Result};

const WIN_FONTS_KEY: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts";
const EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc"];

pub struct Fonts {
    os: Os,
    shell: Arc<dyn Shell>,
    files: FileApplier,
}

/// The per-user font folder, relative to home.
pub fn font_dir(os: Os) -> &'static str {
    match os {
        Os::Windows => "AppData/Local/Microsoft/Windows/Fonts",
        Os::Macos => "Library/Fonts",
        Os::Linux => ".local/share/fonts",
    }
}

/// A font file name Slipstra will write: a plain name with a font extension.
pub fn valid_font_file(name: &str) -> bool {
    let p = Path::new(name);
    p.file_name().and_then(|f| f.to_str()) == Some(name)
        && !name.starts_with('.')
        && p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

impl Fonts {
    pub fn new(os: Os, shell: Arc<dyn Shell>, files: FileApplier) -> Self {
        Self { os, shell, files }
    }

    fn file(item: &Item) -> Result<&str> {
        str_field(item, "file")
            .filter(|f| valid_font_file(f))
            .ok_or_else(|| failed(format!("{} has no usable font file name", item.id)))
    }

    fn target(&self, item: &Item) -> Result<PathBuf> {
        let rel = format!("{}/{}", font_dir(self.os), Self::file(item)?);
        self.files.resolve(&rel).map_err(failed)
    }

    fn registry_name(file: &str) -> String {
        let p = Path::new(file);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(file);
        let kind = match p.extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("otf") => "OpenType",
            _ => "TrueType",
        };
        format!("{stem} ({kind})")
    }

    /// Tell the OS about the font folder's change.
    fn refresh(&self, item: &Item, path: &Path, added: bool) -> Result<()> {
        match self.os {
            Os::Windows => {
                let name = Self::registry_name(Self::file(item)?);
                let shown = path.display().to_string();
                let args: Vec<&str> = if added {
                    vec![
                        "add",
                        WIN_FONTS_KEY,
                        "/v",
                        &name,
                        "/t",
                        "REG_SZ",
                        "/d",
                        &shown,
                        "/f",
                    ]
                } else {
                    vec!["delete", WIN_FONTS_KEY, "/v", &name, "/f"]
                };
                let out = self.shell.run("reg", &args)?;
                if added && !out.success {
                    return Err(failed(format!(
                        "couldn't register the font: {}",
                        out.stderr.trim()
                    )));
                }
            }
            Os::Linux if self.shell.has("fc-cache") => {
                if let Some(dir) = path.parent() {
                    let _ = self
                        .shell
                        .run("fc-cache", &["-f", &dir.display().to_string()]);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl Applier for Fonts {
    fn name(&self) -> &'static str {
        "font"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Font
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let file = str_field(item, "file").unwrap_or(&item.id);
        match action {
            Action::Remove => format!("stop syncing the font {file} (left installed)"),
            Action::Update => format!("update the font {file}"),
            Action::Add => format!("install the font {file}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        self.target(item).map_err(|e| e.to_string())?;
        if *action == Action::Remove {
            return Ok(());
        }
        self.files.content(item).map(drop)
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let path = self.target(item)?;
        match std::fs::read(&path) {
            Ok(bytes) => {
                use base64::Engine as _;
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
        let bytes = self.files.content(item).map_err(failed)?;
        let path = self.target(item)?;
        write_atomic(&path, &bytes)?;
        self.refresh(item, &path, true)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let path = self.target(item)?;
        match before.get("contentBase64").and_then(Value::as_str) {
            Some(b64) => {
                use base64::Engine as _;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| failed(format!("snapshot is damaged: {e}")))?;
                write_atomic(&path, &bytes)?;
                self.refresh(item, &path, true)
            }
            None => {
                remove_if_present(&path)?;
                self.refresh(item, &path, false)
            }
        }
    }
}
