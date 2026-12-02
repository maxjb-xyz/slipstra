//! Steam games from a pick-list. Item `steam:<app id>`, value `{ "appId": 570, "name": "Dota 2" }`.
//!
//! Slipstra asks Steam to install the game through Steam's own `steam://install/<id>` link,
//! which opens Steam's install dialog: the person picks the drive and Steam downloads the
//! game. A game that's already installed is left alone. Removing the item, or undoing the
//! step, never uninstalls a game.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Item, Os};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "steam:";

pub struct SteamGames {
    os: Os,
    shell: Arc<dyn Shell>,
    /// Steam folders to look in; the first that exists is used.
    roots: Vec<PathBuf>,
}

impl SteamGames {
    pub fn new(os: Os, shell: Arc<dyn Shell>, roots: Vec<PathBuf>) -> Self {
        Self { os, shell, roots }
    }

    fn app_id(item: &Item) -> Result<u32> {
        item.id
            .strip_prefix(PREFIX)
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| failed(format!("{} isn't a Steam game", item.id)))
    }

    fn name(item: &Item) -> String {
        item.value
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| item.id.clone())
    }

    fn root(&self) -> Option<&PathBuf> {
        self.roots.iter().find(|r| r.join("steamapps").is_dir())
    }

    fn installed(&self, app_id: u32) -> bool {
        self.root().is_some_and(|root| {
            slipstra_scan::steam::scan_root(root)
                .games
                .iter()
                .any(|g| g.app_id == app_id)
        })
    }

    fn open(&self, url: &str) -> Result<()> {
        let out = match self.os {
            Os::Windows => self.shell.run("cmd", &["/C", "start", "", url])?,
            Os::Macos => self.shell.run("open", &[url])?,
            Os::Linux => self.shell.run("xdg-open", &[url])?,
        };
        if out.success {
            Ok(())
        } else {
            Err(failed(format!(
                "couldn't open Steam: {}",
                out.stderr.trim()
            )))
        }
    }
}

impl Applier for SteamGames {
    fn name(&self) -> &'static str {
        "steam"
    }

    fn handles(&self, item: &Item) -> bool {
        item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = Self::name(item);
        match action {
            Action::Remove => format!("stop syncing {name} (the game stays installed)"),
            _ => format!("ask Steam to install {name}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        Self::app_id(item).map_err(|e| e.to_string())?;
        if *action != Action::Remove && self.root().is_none() {
            return Err("Steam isn't installed on this computer".into());
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        Ok(json!({ "installed": self.installed(Self::app_id(item)?) }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let id = Self::app_id(item)?;
        if self.installed(id) {
            return Ok(());
        }
        self.open(&format!("steam://install/{id}"))
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    /// A game Steam installed stays installed: undo only stops Slipstra asking for it.
    fn restore(&self, _item: &Item, _before: &Value) -> Result<()> {
        Ok(())
    }
}
