//! An app's settings file that means the same on every OS, such as VS Code's
//! `settings.json`. Item `app_config:<app>:<file>`, value
//! `{ "app": "vscode", "file": "settings.json", "content": "..." }` (or `chunks`).
//!
//! The file lives somewhere different on each OS; the catalog says where (`configs` in
//! `catalog/apps/<app>.yaml`). When it lists more than one place, as for an app that may be
//! installed as a Flatpak, the first whose folder exists is used, else the first. Writing,
//! snapshots and undo work as for any other file.

use std::collections::BTreeMap;

use serde_json::Value;
use slipstra_catalog::{CatalogApp, ConfigFile};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use super::file::FileApplier;
use super::str_field;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "app_config:";

pub struct AppConfigs {
    os: Os,
    catalog: BTreeMap<String, CatalogApp>,
    files: FileApplier,
}

/// The item id for one of an app's settings files.
pub fn item_id(app: &str, file: &str) -> String {
    format!("{PREFIX}{app}:{file}")
}

impl AppConfigs {
    pub fn new(os: Os, catalog: BTreeMap<String, CatalogApp>, files: FileApplier) -> Self {
        Self { os, catalog, files }
    }

    fn entry(&self, item: &Item) -> std::result::Result<(&CatalogApp, &ConfigFile), String> {
        let app_id = str_field(item, "app").ok_or("no app named")?;
        let file = str_field(item, "file").ok_or("no file named")?;
        let app = self
            .catalog
            .get(app_id)
            .ok_or_else(|| format!("{app_id} isn't in the app catalog yet"))?;
        let config = app
            .configs
            .iter()
            .find(|c| c.file == file)
            .ok_or_else(|| format!("{} has no settings file called {file}", app.name))?;
        Ok((app, config))
    }

    /// Where the file goes on this computer, relative to home.
    pub fn place(&self, item: &Item) -> std::result::Result<String, String> {
        let (app, config) = self.entry(item)?;
        let paths = config
            .paths
            .get(self.os)
            .map(|p| p.all())
            .unwrap_or_default();
        let first = paths
            .first()
            .ok_or_else(|| format!("{} keeps no {} on this OS", app.name, config.file))?;
        let existing = paths.iter().find(|p| {
            self.files
                .resolve(p)
                .ok()
                .and_then(|abs| abs.parent().map(|d| d.is_dir()))
                .unwrap_or(false)
        });
        Ok(existing.unwrap_or(first).to_string())
    }

    /// The item as a plain file item at this computer's path.
    fn placed(&self, item: &Item) -> Result<Item> {
        let path = self.place(item).map_err(failed)?;
        let mut out = item.clone();
        out.category = Category::File;
        out.value.insert("path".into(), Value::String(path));
        Ok(out)
    }

    fn name(&self, item: &Item) -> String {
        match self.entry(item) {
            Ok((app, config)) => format!("{}'s {}", app.name, config.file),
            Err(_) => item.id.clone(),
        }
    }
}

impl Applier for AppConfigs {
    fn name(&self) -> &'static str {
        "app-config"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::AppConfig && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = AppConfigs::name(self, item);
        match action {
            Action::Remove => format!("stop syncing {name} (left as it is)"),
            Action::Add => format!("set up {name}"),
            Action::Update => format!("update {name}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        let placed = self.placed(item).map_err(|e| e.to_string())?;
        self.files.check(action, &placed)
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        self.files.capture(&self.placed(item)?)
    }

    fn apply(&self, item: &Item) -> Result<()> {
        self.files.apply(&self.placed(item)?)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        self.files.restore(&self.placed(item)?, before)
    }
}
