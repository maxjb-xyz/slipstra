//! Packages installed with a language's own package manager, for the developer profile.
//! Item `tool:cargo:<crate>` or `tool:npm:<package>`, value `{ "manager": "cargo", "name":
//! "ripgrep" }`. Installed per user with `cargo install` and `npm install -g`. Removing the
//! item leaves the package; undo removes one Slipstra installed.

use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use super::str_field;
use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "tool:";

/// A crate or npm package name Slipstra will pass to the package manager.
pub fn valid_name(manager: &str, name: &str) -> bool {
    // Never something the package manager would read as an option.
    if name.starts_with('-') {
        return false;
    }
    let ok_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    match manager {
        "cargo" => {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        }
        "npm" => {
            let bare = name.strip_prefix('@').map_or(Some(name), |scoped| {
                scoped.split_once('/').map(|(scope, pkg)| {
                    if scope.is_empty() || !scope.chars().all(ok_char) {
                        ""
                    } else {
                        pkg
                    }
                })
            });
            bare.is_some_and(|b| {
                !b.is_empty()
                    && !b.starts_with('.')
                    && !b.starts_with('-')
                    && b.chars().all(ok_char)
            })
        }
        _ => false,
    }
}

pub struct DevTools {
    os: Os,
    shell: Arc<dyn Shell>,
}

impl DevTools {
    pub fn new(os: Os, shell: Arc<dyn Shell>) -> Self {
        Self { os, shell }
    }

    fn package(item: &Item) -> std::result::Result<(&str, &str), String> {
        let manager = str_field(item, "manager").ok_or("no package manager named")?;
        let name = str_field(item, "name").ok_or("no package named")?;
        if !valid_name(manager, name) {
            return Err(format!("{manager} package {name:?} isn't a package name"));
        }
        Ok((manager, name))
    }

    fn program(&self, manager: &str) -> &'static str {
        match (manager, self.os) {
            ("npm", Os::Windows) => "npm.cmd",
            ("npm", _) => "npm",
            _ => "cargo",
        }
    }

    fn installed(&self, manager: &str, name: &str) -> Result<bool> {
        let program = self.program(manager);
        Ok(match manager {
            "cargo" => {
                let out = self.shell.run_ok(program, &["install", "--list"])?;
                out.lines()
                    .filter(|l| !l.starts_with(char::is_whitespace))
                    .any(|l| l.split_whitespace().next() == Some(name))
            }
            _ => self
                .shell
                .run(program, &["ls", "-g", "--depth=0", name])
                .is_ok_and(|o| o.success && o.stdout.contains(name)),
        })
    }
}

impl Applier for DevTools {
    fn name(&self) -> &'static str {
        "dev-tool"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Dev && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        match (action, Self::package(item)) {
            (Action::Remove, Ok((_, n))) => format!("stop syncing {n} (stays installed)"),
            (_, Ok(("cargo", n))) => format!("cargo install {n}"),
            (_, Ok((_, n))) => format!("npm install -g {n}"),
            _ => format!("install {}", item.id),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        let (manager, _) = Self::package(item)?;
        if *action != Action::Remove && !self.shell.has(self.program(manager)) {
            return Err(format!("{manager} isn't installed on this computer"));
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let (manager, name) = Self::package(item).map_err(failed)?;
        Ok(json!({ "installed": self.installed(manager, name)? }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let (manager, name) = Self::package(item).map_err(failed)?;
        if self.installed(manager, name)? {
            return Ok(());
        }
        let args: Vec<&str> = match manager {
            "cargo" => vec!["install", "--locked", name],
            _ => vec!["install", "-g", name],
        };
        self.shell.run_ok(self.program(manager), &args).map(drop)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let (manager, name) = Self::package(item).map_err(failed)?;
        if before.get("installed").and_then(Value::as_bool) != Some(false) {
            return Ok(());
        }
        if !self.installed(manager, name)? {
            return Ok(());
        }
        let args: Vec<&str> = match manager {
            "cargo" => vec!["uninstall", name],
            _ => vec!["uninstall", "-g", name],
        };
        self.shell.run_ok(self.program(manager), &args).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names() {
        assert!(valid_name("cargo", "cargo-watch"));
        assert!(!valid_name("cargo", "a b"));
        assert!(!valid_name("cargo", "--git=x"));
        assert!(!valid_name("cargo", "--locked"));
        assert!(!valid_name("npm", "--global"));
        assert!(valid_name("npm", "typescript"));
        assert!(valid_name("npm", "@biomejs/biome"));
        assert!(!valid_name("npm", "@/x"));
        assert!(!valid_name("npm", "../x"));
        assert!(!valid_name("npm", "git+https://x"));
        assert!(!valid_name("pip", "x"));
    }
}
