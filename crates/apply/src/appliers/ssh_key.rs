//! SSH keys the person chose to sync, one by one. Item `ssh_key:<name>`, value
//! `{ "name": "id_ed25519", "content": "<private key>", "public": "<public key>" }`. Like
//! every item it travels end-to-end encrypted.
//!
//! The key is written to `~/.ssh/<name>` readable only by the person, with `<name>.pub` next
//! to it. A different key already there under the same name is never replaced: the step is
//! skipped and says so. Removing the item leaves the key; undo takes away a key Slipstra
//! wrote.

use std::path::PathBuf;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item};

use super::file::{remove_if_present, write_atomic, FileApplier};
use super::str_field;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "ssh_key:";

pub fn valid_key_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(".pub")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
}

pub struct SshKeys {
    files: FileApplier,
}

impl SshKeys {
    pub fn new(files: FileApplier) -> Self {
        Self { files }
    }

    fn paths(&self, item: &Item) -> Result<(PathBuf, PathBuf)> {
        let name = str_field(item, "name")
            .filter(|n| valid_key_name(n))
            .ok_or_else(|| failed(format!("{} has no usable key name", item.id)))?;
        let private = self
            .files
            .resolve(&format!(".ssh/{name}"))
            .map_err(failed)?;
        let public = self
            .files
            .resolve(&format!(".ssh/{name}.pub"))
            .map_err(failed)?;
        Ok((private, public))
    }

    fn key(&self, item: &Item) -> std::result::Result<Vec<u8>, String> {
        self.files.content(item)
    }
}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    write_atomic(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

impl Applier for SshKeys {
    fn name(&self) -> &'static str {
        "ssh-key"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Dev && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = str_field(item, "name").unwrap_or(&item.id);
        match action {
            Action::Remove => format!("stop syncing the SSH key {name} (left as it is)"),
            _ => format!("add the SSH key {name}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        let (private, _) = self.paths(item).map_err(|e| e.to_string())?;
        if *action == Action::Remove {
            return Ok(());
        }
        let key = self.key(item)?;
        match std::fs::read(&private) {
            Ok(here) if here != key => Err(format!(
                "a different key called {} is already here, so it's left alone",
                private.file_name().unwrap_or_default().to_string_lossy()
            )),
            _ => Ok(()),
        }
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let (private, public) = self.paths(item)?;
        Ok(json!({ "private": private.exists(), "public": public.exists() }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let (private, public) = self.paths(item)?;
        let key = self.key(item).map_err(failed)?;
        write_private(&private, &key)?;
        if let Some(text) = str_field(item, "public") {
            write_atomic(&public, text.as_bytes())?;
        }
        Ok(())
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let (private, public) = self.paths(item)?;
        if before.get("private").and_then(Value::as_bool) == Some(false) {
            remove_if_present(&private)?;
        }
        if before.get("public").and_then(Value::as_bool) == Some(false) {
            remove_if_present(&public)?;
        }
        Ok(())
    }
}
