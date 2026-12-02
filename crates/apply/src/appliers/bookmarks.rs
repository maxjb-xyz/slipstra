//! Bookmarks of Chromium browsers (Chrome, Edge, Brave). Item `bookmarks:<browser>`, value
//! `{ "browser": "chrome", "content": "<the Bookmarks file>" }` (or file chunks when large).
//!
//! The browser's own `Bookmarks` file in its default profile is replaced. Sync metadata and
//! the checksum are dropped first: they belong to the computer that wrote them, and the
//! browser rebuilds both. A browser that's open would write its old bookmarks back when it
//! closes, so the step waits until it's closed. The previous file is kept for undo.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use slipstra_core::plan::Action;
use slipstra_core::{Item, Os};

use super::file::{remove_if_present, write_atomic, FileApplier};
use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "bookmarks:";

/// The browsers whose bookmarks Slipstra can carry, with their names as people know them.
pub const BROWSERS: &[(&str, &str)] = &[("chrome", "Chrome"), ("edge", "Edge"), ("brave", "Brave")];

/// The browser's data folder on `os`, relative to home.
pub fn data_dir(browser: &str, os: Os) -> Option<&'static str> {
    Some(match (browser, os) {
        ("chrome", Os::Windows) => "AppData/Local/Google/Chrome/User Data",
        ("chrome", Os::Macos) => "Library/Application Support/Google/Chrome",
        ("chrome", Os::Linux) => ".config/google-chrome",
        ("edge", Os::Windows) => "AppData/Local/Microsoft/Edge/User Data",
        ("edge", Os::Macos) => "Library/Application Support/Microsoft Edge",
        ("edge", Os::Linux) => ".config/microsoft-edge",
        ("brave", Os::Windows) => "AppData/Local/BraveSoftware/Brave-Browser/User Data",
        ("brave", Os::Macos) => "Library/Application Support/BraveSoftware/Brave-Browser",
        ("brave", Os::Linux) => ".config/BraveSoftware/Brave-Browser",
        _ => return None,
    })
}

/// The process to look for to tell whether the browser is open.
fn process(browser: &str, os: Os) -> &'static str {
    match (browser, os) {
        ("chrome", Os::Windows) => "chrome.exe",
        ("chrome", Os::Macos) => "Google Chrome",
        ("chrome", Os::Linux) => "chrome",
        ("edge", Os::Windows) => "msedge.exe",
        ("edge", Os::Macos) => "Microsoft Edge",
        ("edge", Os::Linux) => "msedge",
        ("brave", Os::Windows) => "brave.exe",
        ("brave", Os::Macos) => "Brave Browser",
        _ => "brave",
    }
}

/// A Bookmarks file ready for another computer: without sync metadata or checksum.
pub fn portable(content: &[u8]) -> Result<Vec<u8>> {
    let mut doc: Value = serde_json::from_slice(content)
        .map_err(|e| failed(format!("the bookmarks aren't valid: {e}")))?;
    let obj = doc
        .as_object_mut()
        .filter(|o| o.get("roots").is_some_and(Value::is_object))
        .ok_or_else(|| failed("the bookmarks have no folders"))?;
    obj.remove("sync_metadata");
    obj.remove("checksum");
    Ok(serde_json::to_vec_pretty(&doc)?)
}

pub struct Bookmarks {
    os: Os,
    shell: Arc<dyn Shell>,
    files: FileApplier,
}

impl Bookmarks {
    pub fn new(os: Os, shell: Arc<dyn Shell>, files: FileApplier) -> Self {
        Self { os, shell, files }
    }

    fn browser(item: &Item) -> Result<&'static str> {
        let b = item.id.strip_prefix(PREFIX).unwrap_or("");
        BROWSERS
            .iter()
            .find(|(id, _)| *id == b)
            .map(|(id, _)| *id)
            .ok_or_else(|| failed(format!("{} isn't a browser Slipstra knows", item.id)))
    }

    fn label(item: &Item) -> &'static str {
        let b = item.id.strip_prefix(PREFIX).unwrap_or("");
        BROWSERS
            .iter()
            .find(|(id, _)| *id == b)
            .map_or("browser", |(_, name)| *name)
    }

    fn profile(&self, item: &Item) -> Result<PathBuf> {
        let dir =
            data_dir(Self::browser(item)?, self.os).ok_or_else(|| failed("unknown browser"))?;
        self.files
            .resolve(&format!("{dir}/Default"))
            .map_err(failed)
    }

    fn running(&self, browser: &str) -> bool {
        let name = process(browser, self.os);
        match self.os {
            Os::Windows => self
                .shell
                .run("tasklist", &["/FI", &format!("IMAGENAME eq {name}"), "/NH"])
                .is_ok_and(|o| o.stdout.to_lowercase().contains(&name.to_lowercase())),
            _ => self
                .shell
                .run("pgrep", &["-x", name])
                .is_ok_and(|o| o.success),
        }
    }
}

impl Applier for Bookmarks {
    fn name(&self) -> &'static str {
        "bookmarks"
    }

    fn handles(&self, item: &Item) -> bool {
        item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = Self::label(item);
        match action {
            Action::Remove => format!("stop syncing {name} bookmarks (left as they are)"),
            _ => format!("replace {name} bookmarks"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        let browser = Self::browser(item).map_err(|e| e.to_string())?;
        if *action == Action::Remove {
            return Ok(());
        }
        let profile = self.profile(item).map_err(|e| e.to_string())?;
        if !profile.is_dir() {
            return Err(format!(
                "open {} once on this computer first",
                Self::label(item)
            ));
        }
        if self.running(browser) {
            return Err(format!("waiting for {} to be closed", Self::label(item)));
        }
        self.files.content(item).map(drop)
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let path = self.profile(item)?.join("Bookmarks");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(serde_json::json!({
                "exists": true,
                "content": String::from_utf8_lossy(&bytes),
            })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(serde_json::json!({ "exists": false }))
            }
            Err(e) => Err(e.into()),
        }
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let bytes = portable(&self.files.content(item).map_err(failed)?)?;
        let profile = self.profile(item)?;
        write_atomic(&profile.join("Bookmarks"), &bytes)?;
        // Chrome restores this backup when the main file looks damaged; keep them the same.
        remove_if_present(&profile.join("Bookmarks.bak"))
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let path = self.profile(item)?.join("Bookmarks");
        match before.get("content").and_then(Value::as_str) {
            Some(text) => write_atomic(&path, text.as_bytes()),
            None => remove_if_present(&path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_bookmarks_drop_machine_specific_parts() {
        let raw = br#"{"checksum":"abc","roots":{"bookmark_bar":{"children":[]}},"sync_metadata":"xyz","version":1}"#;
        let out: Value = serde_json::from_slice(&portable(raw).unwrap()).unwrap();
        assert!(out.get("checksum").is_none());
        assert!(out.get("sync_metadata").is_none());
        assert_eq!(out["version"], 1);
        assert!(portable(b"{}").is_err());
        assert!(portable(b"not json").is_err());
    }

    #[test]
    fn every_browser_has_a_folder_on_every_os() {
        for (b, _) in BROWSERS {
            for os in [Os::Windows, Os::Macos, Os::Linux] {
                assert!(data_dir(b, os).is_some());
            }
        }
    }
}
