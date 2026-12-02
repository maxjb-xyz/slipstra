//! App installs through each OS's package manager, using the catalog.
//!
//! Item id `app:<catalog id>`. Without admin rights the agent can use winget (Windows),
//! Homebrew (macOS) and Flatpak per user (Linux). apt and snap need the elevated helper,
//! which arrives in Phase 3, so those steps are skipped with a reason.
//!
//! Removing an app from a profile never uninstalls it; it only stops syncing it. An app is
//! uninstalled only when undo reverses the install that Slipstra itself did.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_catalog::CatalogApp;
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Winget,
    BrewCask,
    Brew,
    Flatpak,
}

impl Manager {
    pub fn label(self) -> &'static str {
        match self {
            Manager::Winget => "winget",
            Manager::BrewCask | Manager::Brew => "Homebrew",
            Manager::Flatpak => "Flatpak",
        }
    }

    fn program(self) -> &'static str {
        match self {
            Manager::Winget => "winget",
            Manager::BrewCask | Manager::Brew => "brew",
            Manager::Flatpak => "flatpak",
        }
    }

    fn is_installed_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec!["list", "--id", pkg, "--exact", "--accept-source-agreements"],
            Manager::BrewCask => vec!["list", "--cask", pkg],
            Manager::Brew => vec!["list", "--formula", pkg],
            Manager::Flatpak => vec!["info", pkg],
        }
    }

    pub fn install_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec![
                "install",
                "--id",
                pkg,
                "--exact",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
            ],
            Manager::BrewCask => vec!["install", "--cask", pkg],
            Manager::Brew => vec!["install", "--formula", pkg],
            Manager::Flatpak => vec![
                "install",
                "--user",
                "-y",
                "--noninteractive",
                "flathub",
                pkg,
            ],
        }
    }

    fn uninstall_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec!["uninstall", "--id", pkg, "--exact", "--silent"],
            Manager::BrewCask => vec!["uninstall", "--cask", pkg],
            Manager::Brew => vec!["uninstall", "--formula", pkg],
            Manager::Flatpak => vec!["uninstall", "--user", "-y", "--noninteractive", pkg],
        }
    }
}

pub struct Packages {
    os: Os,
    shell: Arc<dyn Shell>,
    catalog: BTreeMap<String, CatalogApp>,
}

impl Packages {
    pub fn new(os: Os, shell: Arc<dyn Shell>, catalog: BTreeMap<String, CatalogApp>) -> Self {
        Self { os, shell, catalog }
    }

    fn app(&self, item: &Item) -> Option<&CatalogApp> {
        self.catalog.get(item.id.strip_prefix("app:")?)
    }

    /// The package manager and package id for one catalog app on this OS.
    fn package(&self, app: &CatalogApp) -> Option<(Manager, String)> {
        let p = &app.packages;
        match self.os {
            Os::Windows => p.winget.clone().map(|id| (Manager::Winget, id)),
            Os::Macos => p
                .brew_cask
                .clone()
                .map(|id| (Manager::BrewCask, id))
                .or_else(|| p.brew.clone().map(|id| (Manager::Brew, id))),
            Os::Linux => p.flatpak.clone().map(|id| (Manager::Flatpak, id)),
        }
    }

    /// The app that's installed for this item here: the app itself, or the catalog's
    /// alternative on an OS it doesn't run on (CotEditor on a Mac for Notepad++).
    pub fn target(&self, item: &Item) -> std::result::Result<&CatalogApp, String> {
        let app = self
            .app(item)
            .ok_or_else(|| format!("{} isn't in the app catalog yet", item.id))?;
        if self.package(app).is_some() {
            return Ok(app);
        }
        if let Some(alt) = app
            .alternatives
            .get(self.os)
            .and_then(|id| self.catalog.get(id))
            .filter(|a| self.package(a).is_some())
        {
            return Ok(alt);
        }
        let p = &app.packages;
        if self.os == Os::Linux && (p.apt.is_some() || p.snap.is_some()) {
            Err(format!("{} needs admin rights to install here; that comes with the helper in a later update", app.name))
        } else {
            Err(format!("{} has no package for this OS yet", app.name))
        }
    }

    /// The package manager and package id to install for this item on this OS.
    pub fn choose(&self, item: &Item) -> std::result::Result<(Manager, String), String> {
        let app = self.target(item)?;
        self.package(app)
            .ok_or_else(|| format!("{} has no package for this OS yet", app.name))
    }

    fn resolved(&self, item: &Item) -> Result<(Manager, String)> {
        self.choose(item).map_err(failed)
    }

    fn installed(&self, m: Manager, pkg: &str) -> Result<bool> {
        let out = self
            .shell
            .run(m.program(), &m.is_installed_args(pkg))
            .map_err(|e| failed(format!("couldn't run {}: {e}", m.program())))?;
        // winget exits 0 even with no match on some versions; it prints the id when found.
        Ok(out.success && (m != Manager::Winget || out.stdout.contains(pkg)))
    }

    fn install(&self, m: Manager, pkg: &str) -> Result<()> {
        self.shell
            .run_ok(m.program(), &m.install_args(pkg))
            .map(drop)
    }

    fn uninstall(&self, m: Manager, pkg: &str) -> Result<()> {
        self.shell
            .run_ok(m.program(), &m.uninstall_args(pkg))
            .map(drop)
    }
}

impl Applier for Packages {
    fn name(&self) -> &'static str {
        "package"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::App && item.id.starts_with("app:")
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = self
            .app(item)
            .map_or_else(|| item.id.clone(), |a| a.name.clone());
        if *action == Action::Remove {
            return format!("stop syncing {name} (stays installed)");
        }
        match (self.target(item), self.choose(item)) {
            (Ok(t), Ok((m, _))) if t.name != name => {
                format!("install {} instead of {name}, with {}", t.name, m.label())
            }
            (_, Ok((m, _))) => format!("install {name} with {}", m.label()),
            _ => format!("install {name}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        let (m, _) = self.choose(item)?;
        if !self.shell.has(m.program()) {
            return Err(format!("{} isn't installed on this computer", m.label()));
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        match self.choose(item) {
            Ok((m, pkg)) => Ok(json!({ "installed": self.installed(m, &pkg)? })),
            // Removal of an app with no package here needs no snapshot.
            Err(_) => Ok(Value::Null),
        }
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let (m, pkg) = self.resolved(item)?;
        if self.installed(m, &pkg)? {
            return Ok(());
        }
        self.install(m, &pkg)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let Some(was) = before.get("installed").and_then(Value::as_bool) else {
            return Ok(());
        };
        let (m, pkg) = self.resolved(item)?;
        match (was, self.installed(m, &pkg)?) {
            (false, true) => self.uninstall(m, &pkg),
            (true, false) => self.install(m, &pkg),
            _ => Ok(()),
        }
    }
}
