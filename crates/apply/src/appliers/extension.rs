//! Chrome extensions from the Web Store. Item `extension:chrome:<id>`, value
//! `{ "browser": "chrome", "name": "uBlock Origin" }`.
//!
//! Chrome's "external extensions" mechanism is used, which needs no admin rights on:
//!
//! - macOS: a `<id>.json` file in `~/Library/Application Support/Google/Chrome/External
//!   Extensions`;
//! - Windows: a key under `HKCU\Software\Google\Chrome\Extensions`.
//!
//! - Linux: a `<id>.json` file in `/usr/share/google-chrome/extensions`, a system folder, so
//!   the elevated helper writes it (`pkexec slipstra-agent helper add-extension chrome <id>`,
//!   one password prompt). Only Chrome installed as a system package reads it: the Flathub
//!   Chrome is sandboxed away from it, so those steps are skipped with the reason.
//!
//! Chrome installs the extension from the Web Store on its next start and asks the person
//! to turn it on.
//!
//! Removing the item from a profile leaves the extension installed: it only stops syncing.
//! Undo takes away the entry Slipstra added.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "extension:chrome:";
const UPDATE_URL: &str = "https://clients2.google.com/service/update2/crx";
const WIN_KEY: &str = r"HKCU\Software\Google\Chrome\Extensions";
/// Where Chrome on Linux looks for external extensions.
pub const LINUX_DIR: &str = "/usr/share/google-chrome/extensions";

pub struct ChromeExtensions {
    os: Os,
    shell: Arc<dyn Shell>,
    home: Option<PathBuf>,
    /// The agent binary, whose `helper` subcommand writes the system folder as root.
    helper: Option<PathBuf>,
}

impl ChromeExtensions {
    pub fn new(os: Os, shell: Arc<dyn Shell>, home: Option<PathBuf>) -> Self {
        Self {
            os,
            shell,
            home,
            helper: None,
        }
    }

    pub fn with_helper(mut self, helper: Option<PathBuf>) -> Self {
        self.helper = helper;
        self
    }

    /// Chrome installed as a system package, which reads [`LINUX_DIR`].
    fn linux_chrome(&self) -> bool {
        ["google-chrome-stable", "google-chrome"]
            .iter()
            .any(|p| self.shell.has(p))
    }

    fn run_helper(&self, action: &str, id: &str) -> Result<()> {
        let helper = self
            .helper
            .as_ref()
            .ok_or_else(|| failed("the admin helper isn't available"))?;
        let exe = helper.display().to_string();
        self.shell
            .run_ok("pkexec", &[&exe, "helper", action, "chrome", id])
            .map(drop)
    }

    fn linux_file(id: &str) -> PathBuf {
        PathBuf::from(LINUX_DIR).join(format!("{id}.json"))
    }

    fn ext_id(item: &Item) -> Result<&str> {
        item.id
            .strip_prefix(PREFIX)
            .filter(|id| id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b)))
            .ok_or_else(|| failed(format!("{} isn't a Chrome extension id", item.id)))
    }

    fn name(item: &Item) -> String {
        item.value
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| item.id.trim_start_matches(PREFIX).to_string())
    }

    fn mac_file(&self, id: &str) -> Result<PathBuf> {
        let home = self
            .home
            .as_ref()
            .ok_or_else(|| failed("can't find the home folder"))?;
        Ok(home
            .join("Library/Application Support/Google/Chrome/External Extensions")
            .join(format!("{id}.json")))
    }

    fn win_key(id: &str) -> String {
        format!(r"{WIN_KEY}\{id}")
    }

    fn write_entry(&self, id: &str, mac_content: &str) -> Result<()> {
        match self.os {
            Os::Macos => {
                let path = self.mac_file(id)?;
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(path, mac_content)?;
                Ok(())
            }
            Os::Windows => self
                .shell
                .run_ok(
                    "reg",
                    &[
                        "add",
                        &Self::win_key(id),
                        "/v",
                        "update_url",
                        "/t",
                        "REG_SZ",
                        "/d",
                        UPDATE_URL,
                        "/f",
                    ],
                )
                .map(drop),
            Os::Linux => self.run_helper("add-extension", id),
        }
    }

    fn delete_entry(&self, id: &str) -> Result<()> {
        match self.os {
            Os::Macos => match std::fs::remove_file(self.mac_file(id)?) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            },
            Os::Windows => self
                .shell
                .run_ok("reg", &["delete", &Self::win_key(id), "/f"])
                .map(drop),
            Os::Linux => self.run_helper("remove-extension", id),
        }
    }
}

const LINUX_FLATPAK: &str = "Chrome from Flathub can't take extensions from outside its sandbox: sign in to Chrome to sync them";

pub fn mac_entry() -> String {
    json!({ "external_update_url": UPDATE_URL }).to_string()
}

impl Applier for ChromeExtensions {
    fn name(&self) -> &'static str {
        "extension"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Extension && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = Self::name(item);
        match action {
            Action::Remove => format!("stop syncing the {name} Chrome extension (left installed)"),
            _ if self.os == Os::Linux => format!(
                "add the {name} extension to Chrome (asks for your password; Chrome asks you to turn it on)"
            ),
            _ => format!("add the {name} extension to Chrome (Chrome asks you to turn it on)"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        Self::ext_id(item).map_err(|e| e.to_string())?;
        if self.os == Os::Linux {
            if !self.linux_chrome() {
                return Err(LINUX_FLATPAK.into());
            }
            if self.helper.is_none() || !self.shell.has("pkexec") {
                return Err("adding Chrome extensions on Linux needs admin rights, and the admin helper isn't here".into());
            }
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let id = Self::ext_id(item)?;
        Ok(match self.os {
            Os::Macos => match std::fs::read_to_string(self.mac_file(id)?) {
                Ok(text) => json!({ "file": text }),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({ "file": null }),
                Err(e) => return Err(e.into()),
            },
            Os::Windows => {
                let present = self
                    .shell
                    .run("reg", &["query", &Self::win_key(id)])
                    .is_ok_and(|o| o.success);
                json!({ "present": present })
            }
            Os::Linux => match std::fs::read_to_string(Self::linux_file(id)) {
                Ok(text) => json!({ "file": text }),
                Err(_) => json!({ "file": null }),
            },
        })
    }

    fn apply(&self, item: &Item) -> Result<()> {
        self.write_entry(Self::ext_id(item)?, &mac_entry())
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let id = Self::ext_id(item)?;
        match self.os {
            Os::Macos => match before.get("file").and_then(Value::as_str) {
                Some(text) => self.write_entry(id, text),
                None => self.delete_entry(id),
            },
            // A key that was already there had Chrome's own value; leave it.
            Os::Windows => match before.get("present").and_then(Value::as_bool) {
                Some(false) => self.delete_entry(id),
                _ => Ok(()),
            },
            // A file that was already there is left as it was.
            Os::Linux => match before.get("file") {
                Some(Value::Null) => self.delete_entry(id),
                _ => Ok(()),
            },
        }
    }
}
