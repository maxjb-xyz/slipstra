//! Safe app updates. Item `update:<catalog id>` (never synced: run on its own with
//! `Engine::run_once`). The update goes through the app's package manager; then the app is
//! started to check it still opens, and if it doesn't, it's put back to the version it had.
//! Undo from the Timeline does the same.
//!
//! Going back: Flatpak returns to the exact commit it had, winget installs the old version
//! again. Homebrew can't go back, so its updates can't be rolled back; the plan says so.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use slipstra_catalog::CatalogApp;
use slipstra_core::plan::Action;
use slipstra_core::{Category, Hlc, Item, Os};

use super::package::{Manager, Packages};
use super::str_field;
use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "update:";
const LAUNCH_WAIT: Duration = Duration::from_secs(8);

/// An update one of the package managers offers for a catalog app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {
    pub app: String,
    pub name: String,
    pub manager: String,
    pub current: Option<String>,
    pub latest: Option<String>,
    /// Whether a failed update can be put back.
    pub can_roll_back: bool,
}

/// The item that updates `app`.
pub fn item(app: &str) -> Item {
    let mut value = serde_json::Map::new();
    value.insert("app".into(), app.into());
    Item {
        id: format!("{PREFIX}{app}"),
        category: Category::App,
        scope: slipstra_core::Scope::Everywhere,
        version: Hlc {
            millis: 0,
            counter: 0,
            node: "local".into(),
        },
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value,
    }
}

fn app_item(app: &str) -> Item {
    let mut i = item(app);
    i.id = format!("app:{app}");
    i
}

/// Rows of a winget table (`winget upgrade`, `winget list`), as (id, version, available).
pub fn parse_winget(out: &str) -> Vec<(String, String, Option<String>)> {
    let lines: Vec<&str> = out.lines().collect();
    let Some(h) = lines
        .iter()
        .position(|l| l.contains("Id") && l.contains("Version"))
    else {
        return vec![];
    };
    // The header may follow a progress spinner on the same line.
    let header = lines[h];
    let col = |name: &str| header.find(name);
    let (Some(id), Some(version)) = (col(" Id ").map(|i| i + 1), col(" Version")) else {
        return vec![];
    };
    let version = version + 1;
    let available = col(" Available").map(|i| i + 1);
    let source = col(" Source").map(|i| i + 1);
    let cut = |l: &str, a: usize, b: Option<usize>| -> String {
        let chars: Vec<char> = l.chars().collect();
        let end = b.unwrap_or(chars.len()).min(chars.len());
        chars
            .get(a..end)
            .map(|c| c.iter().collect::<String>())
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    lines[h + 1..]
        .iter()
        .filter(|l| !l.starts_with('-') && l.chars().count() > version)
        .map(|l| {
            let id_s = cut(l, id, Some(version));
            let v = cut(l, version, available.or(source));
            let a = available
                .map(|a| cut(l, a, source))
                .filter(|s| !s.is_empty());
            (id_s, v, a)
        })
        .filter(|(i, v, _)| !i.is_empty() && !v.is_empty() && !i.contains(' '))
        .collect()
}

/// `brew outdated --json=v2`, as (name, installed, latest).
pub fn parse_brew(out: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let Ok(v) = serde_json::from_str::<Value>(out) else {
        return vec![];
    };
    ["formulae", "casks"]
        .iter()
        .flat_map(|k| v[k].as_array().cloned().unwrap_or_default())
        .filter_map(|e| {
            let name = e["name"].as_str()?.to_string();
            let installed = e["installed_versions"]
                .as_array()
                .and_then(|a| a.last())
                .and_then(Value::as_str)
                .map(str::to_string);
            let latest = e["current_version"].as_str().map(str::to_string);
            Some((name, installed, latest))
        })
        .collect()
}

/// Tab-separated `application<TAB>version` lines from flatpak.
pub fn parse_flatpak(out: &str) -> BTreeMap<String, String> {
    out.lines()
        .filter_map(|l| {
            let mut parts = l.split('\t');
            let id = parts.next()?.trim();
            (!id.is_empty()).then(|| {
                (
                    id.to_string(),
                    parts.next().unwrap_or("").trim().to_string(),
                )
            })
        })
        .collect()
}

pub struct Updates {
    os: Os,
    shell: Arc<dyn Shell>,
    catalog: BTreeMap<String, CatalogApp>,
    packages: Packages,
}

impl Updates {
    pub fn new(os: Os, shell: Arc<dyn Shell>, catalog: BTreeMap<String, CatalogApp>) -> Self {
        let packages = Packages::new(os, shell.clone(), catalog.clone());
        Self {
            os,
            shell,
            catalog,
            packages,
        }
    }

    fn target(&self, item: &Item) -> std::result::Result<(&CatalogApp, Manager, String), String> {
        let app_id = str_field(item, "app").ok_or("no app named")?;
        let app = self
            .catalog
            .get(app_id)
            .ok_or_else(|| format!("{app_id} isn't in the app catalog"))?;
        let (m, pkg) = self.packages.choose(&app_item(app_id))?;
        if matches!(m, Manager::Apt | Manager::Snap) {
            return Err("system packages update with the rest of the system".into());
        }
        Ok((app, m, pkg))
    }

    /// Updates the package managers offer for catalog apps installed here.
    pub fn available(&self) -> Vec<AppUpdate> {
        // Package id → catalog app, for the manager this OS uses.
        let mut by_pkg: BTreeMap<String, (&CatalogApp, Manager)> = BTreeMap::new();
        for app in self.catalog.values() {
            if let Ok((m, pkg)) = self.packages.choose(&app_item(&app.id)) {
                if app.id
                    == self
                        .packages
                        .target(&app_item(&app.id))
                        .map(|a| a.id.clone())
                        .unwrap_or_default()
                {
                    by_pkg.insert(pkg.to_lowercase(), (app, m));
                }
            }
        }
        let found: Vec<(String, Option<String>, Option<String>)> = match self.os {
            Os::Windows => self
                .shell
                .run("winget", &["upgrade", "--accept-source-agreements"])
                .map(|o| {
                    parse_winget(&o.stdout)
                        .into_iter()
                        .map(|(id, v, a)| (id, Some(v), a))
                        .collect()
                })
                .unwrap_or_default(),
            Os::Macos => self
                .shell
                .run("brew", &["outdated", "--json=v2"])
                .map(|o| parse_brew(&o.stdout))
                .unwrap_or_default(),
            Os::Linux => {
                let latest = self
                    .shell
                    .run(
                        "flatpak",
                        &[
                            "remote-ls",
                            "--user",
                            "--updates",
                            "--columns=application,version",
                        ],
                    )
                    .map(|o| parse_flatpak(&o.stdout))
                    .unwrap_or_default();
                let installed = self
                    .shell
                    .run(
                        "flatpak",
                        &["list", "--user", "--app", "--columns=application,version"],
                    )
                    .map(|o| parse_flatpak(&o.stdout))
                    .unwrap_or_default();
                latest
                    .into_iter()
                    .map(|(id, v)| {
                        let cur = installed.get(&id).cloned().filter(|s| !s.is_empty());
                        (id, cur, Some(v).filter(|s| !s.is_empty()))
                    })
                    .collect()
            }
        };
        let mut out: Vec<AppUpdate> = found
            .into_iter()
            .filter_map(|(pkg, current, latest)| {
                let (app, m) = by_pkg.get(&pkg.to_lowercase())?;
                Some(AppUpdate {
                    app: app.id.clone(),
                    name: app.name.clone(),
                    manager: m.label().to_string(),
                    current,
                    latest,
                    can_roll_back: !matches!(m, Manager::Brew | Manager::BrewCask),
                })
            })
            .collect();
        out.sort_by_key(|u| u.name.to_lowercase());
        out
    }

    fn version(&self, m: Manager, pkg: &str) -> Option<String> {
        match m {
            Manager::Winget => {
                let out = self
                    .shell
                    .run(
                        "winget",
                        &["list", "--id", pkg, "--exact", "--accept-source-agreements"],
                    )
                    .ok()?;
                parse_winget(&out.stdout)
                    .into_iter()
                    .next()
                    .map(|(_, v, _)| v)
            }
            Manager::Flatpak => {
                let out = self
                    .shell
                    .run("flatpak", &["info", "--user", "--show-commit", pkg])
                    .ok()?;
                out.success
                    .then(|| out.stdout.trim().to_string())
                    .filter(|s| !s.is_empty())
            }
            Manager::Brew | Manager::BrewCask => {
                let out = self.shell.run("brew", &["list", "--versions", pkg]).ok()?;
                out.stdout.split_whitespace().nth(1).map(str::to_string)
            }
            Manager::Apt | Manager::Snap | Manager::Pacman | Manager::Aur => None,
        }
    }

    /// Start the app to see that it opens. Only where Slipstra knows how to start it.
    fn opens(&self, app: &CatalogApp, m: Manager, pkg: &str) -> Result<bool> {
        let ok = match m {
            Manager::Flatpak => self.shell.launch("flatpak", &["run", pkg], LAUNCH_WAIT)?,
            Manager::BrewCask => self.shell.launch("open", &["-a", &app.name], LAUNCH_WAIT)?,
            _ => true,
        };
        Ok(ok)
    }
}

impl Applier for Updates {
    fn name(&self) -> &'static str {
        "update"
    }

    fn handles(&self, item: &Item) -> bool {
        item.id.starts_with(PREFIX)
    }

    fn describe(&self, _action: &Action, item: &Item) -> String {
        match self.target(item) {
            Ok((app, m, _)) => {
                let check = if matches!(m, Manager::Flatpak | Manager::BrewCask) {
                    " and check it opens"
                } else {
                    ""
                };
                let back = if matches!(m, Manager::Brew | Manager::BrewCask) {
                    " (Homebrew can't go back to the old version)"
                } else {
                    ""
                };
                format!("update {} with {}{check}{back}", app.name, m.label())
            }
            Err(_) => format!("update {}", str_field(item, "app").unwrap_or(&item.id)),
        }
    }

    fn check(&self, _action: &Action, item: &Item) -> std::result::Result<(), String> {
        let (_, m, _) = self.target(item)?;
        if !self.shell.has(match m {
            Manager::Winget => "winget",
            Manager::Brew | Manager::BrewCask => "brew",
            _ => "flatpak",
        }) {
            return Err(format!("{} isn't installed on this computer", m.label()));
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let (_, m, pkg) = self.target(item).map_err(failed)?;
        Ok(json!({ "version": self.version(m, &pkg) }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let (app, m, pkg) = self.target(item).map_err(failed)?;
        let p = pkg.as_str();
        let (program, args): (&str, Vec<&str>) = match m {
            Manager::Winget => (
                "winget",
                vec![
                    "upgrade",
                    "--id",
                    p,
                    "--exact",
                    "--silent",
                    "--accept-package-agreements",
                    "--accept-source-agreements",
                ],
            ),
            Manager::BrewCask => ("brew", vec!["upgrade", "--cask", p]),
            Manager::Brew => ("brew", vec!["upgrade", "--formula", p]),
            Manager::Flatpak => (
                "flatpak",
                vec!["update", "--user", "-y", "--noninteractive", p],
            ),
            Manager::Apt | Manager::Snap | Manager::Pacman | Manager::Aur => {
                return Err(failed("not updated here"))
            }
        };
        self.shell.run_ok(program, &args)?;
        if !self.opens(app, m, p)? {
            return Err(failed(format!("{} didn't open after the update", app.name)));
        }
        Ok(())
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let (app, m, pkg) = self.target(item).map_err(failed)?;
        let Some(old) = before.get("version").and_then(Value::as_str) else {
            return Err(failed(format!(
                "Slipstra didn't know {}'s old version",
                app.name
            )));
        };
        let commit = format!("--commit={old}");
        let (program, args): (&str, Vec<&str>) = match m {
            Manager::Flatpak => (
                "flatpak",
                vec!["update", "--user", "-y", "--noninteractive", &commit, &pkg],
            ),
            Manager::Winget => (
                "winget",
                vec![
                    "install",
                    "--id",
                    &pkg,
                    "--exact",
                    "--version",
                    old,
                    "--force",
                    "--silent",
                    "--accept-package-agreements",
                    "--accept-source-agreements",
                ],
            ),
            _ => {
                return Err(failed(
                    "Homebrew can't go back to an older version".to_string(),
                ))
            }
        };
        self.shell.run_ok(program, &args).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_winget_tables() {
        let out =
            "\r   - \r\nName               Id                         Version Available Source\r\n\
---------------------------------------------------------------------------\r\n\
Visual Studio Code Microsoft.VisualStudioCode 1.95.0  1.96.0    winget\r\n\
7-Zip 23.01 (x64)  7zip.7zip                  23.01   24.08     winget\r\n\
2 upgrades available.\r\n";
        let rows = parse_winget(out);
        assert_eq!(
            rows,
            [
                (
                    "Microsoft.VisualStudioCode".to_string(),
                    "1.95.0".to_string(),
                    Some("1.96.0".to_string())
                ),
                ("7zip.7zip".into(), "23.01".into(), Some("24.08".into())),
            ]
        );
    }

    #[test]
    fn reads_brew_and_flatpak() {
        let brew = r#"{"formulae":[{"name":"neovim","installed_versions":["0.10.1"],"current_version":"0.10.2"}],
            "casks":[{"name":"visual-studio-code","installed_versions":["1.95.0"],"current_version":"1.96.0"}]}"#;
        let got = parse_brew(brew);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].0, "visual-studio-code");
        assert_eq!(got[1].2.as_deref(), Some("1.96.0"));
        let f = parse_flatpak("com.visualstudio.code\t1.96.0\norg.gimp.GIMP\t\n");
        assert_eq!(f["com.visualstudio.code"], "1.96.0");
        assert_eq!(f["org.gimp.GIMP"], "");
    }
}
