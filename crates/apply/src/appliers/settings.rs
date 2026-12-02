//! OS settings that mean the same everywhere, like showing file extensions. Item
//! `setting:<id>`, value `{ "on": true }`. The table of settings and where each OS keeps
//! them is in `slipstra_scan::settings`, shared with the scan.
//!
//! Removing the item leaves the setting as it is. Undo puts back each value as it was, or
//! clears it when it wasn't set.

use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};
use slipstra_scan::settings::{find, Setting, Store, Write, PREFIX};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub struct Settings {
    os: Os,
    shell: Arc<dyn Shell>,
}

impl Settings {
    pub fn new(os: Os, shell: Arc<dyn Shell>) -> Self {
        Self { os, shell }
    }

    fn setting(item: &Item) -> std::result::Result<&'static Setting, String> {
        find(&item.id).ok_or_else(|| format!("Slipstra doesn't know the setting {}", item.id))
    }

    fn writes(&self, item: &Item) -> std::result::Result<&'static [Write], String> {
        let s = Self::setting(item)?;
        let writes = s.on(self.os);
        if writes.is_empty() {
            return Err(format!("{} has no match on this OS", s.label));
        }
        Ok(writes)
    }

    fn wanted(item: &Item) -> std::result::Result<bool, String> {
        item.value
            .get("on")
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("{} needs a true/false \"on\" value", item.id))
    }

    fn run(&self, (cmd, args): (&str, Vec<String>)) -> Result<String> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.shell.run_ok(cmd, &args)
    }

    fn read(&self, store: &Store) -> Option<String> {
        let (cmd, args) = store.read();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.shell.run(cmd, &args).ok()?;
        out.success.then(|| store.parse(&out.stdout)).flatten()
    }

    fn program(&self) -> &'static str {
        match self.os {
            Os::Windows => "reg",
            Os::Macos => "defaults",
            Os::Linux => "gsettings",
        }
    }
}

impl Applier for Settings {
    fn name(&self) -> &'static str {
        "setting"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Setting && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let label = Self::setting(item).map_or_else(|_| item.id.clone(), |s| s.label.to_string());
        match (action, Self::wanted(item)) {
            (Action::Remove, _) => format!("stop syncing \"{label}\" (left as it is)"),
            (_, Ok(true)) => format!("turn on \"{label}\""),
            (_, Ok(false)) => format!("turn off \"{label}\""),
            (_, Err(_)) => format!("set \"{label}\""),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        self.writes(item)?;
        Self::wanted(item)?;
        if !self.shell.has(self.program()) {
            return Err(format!(
                "{} isn't available on this computer",
                self.program()
            ));
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let Ok(writes) = self.writes(item) else {
            return Ok(Value::Null);
        };
        let values: Vec<Option<String>> = writes.iter().map(|w| self.read(&w.store)).collect();
        Ok(json!({ "values": values }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let writes = self.writes(item).map_err(failed)?;
        let on = Self::wanted(item).map_err(failed)?;
        for w in writes {
            self.run(w.store.write(if on { w.on } else { w.off }))?;
        }
        Ok(())
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let Some(values) = before.get("values").and_then(Value::as_array) else {
            return Ok(());
        };
        let writes = self.writes(item).map_err(failed)?;
        for (w, v) in writes.iter().zip(values) {
            match v.as_str() {
                Some(raw) => self.run(w.store.write(raw))?,
                // It wasn't set; clearing a value that's still not there is fine.
                None => {
                    let _ = self.run(w.store.clear());
                    String::new()
                }
            };
        }
        Ok(())
    }
}
