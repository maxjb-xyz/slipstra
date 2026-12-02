//! App installs through each OS's package manager, using the catalog.
//!
//! Item id `app:<catalog id>`. Without admin rights the agent uses winget (Windows),
//! Homebrew (macOS) and Flatpak per user (Linux). On Linux without Flatpak (or for an app
//! with no Flatpak), apt and snap go through the elevated helper: `pkexec slipstra-agent
//! helper install apt <catalog id>`, which shows the system's password prompt and only
//! installs packages the catalog lists.
//!
//! A Mac without Homebrew gets it set up on the first install: the agent downloads
//! Homebrew's signed installer package, checks it with Gatekeeper, and installs it with
//! macOS's own admin password prompt, once.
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
    /// Through the elevated helper.
    Apt,
    /// Through the elevated helper.
    Snap,
}

/// An apt or snap package name the helper will pass on: lowercase letters, digits and
/// `.+-`, starting with a letter or digit.
pub fn valid_system_package(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '+' | '-'))
}

impl Manager {
    pub fn label(self) -> &'static str {
        match self {
            Manager::Winget => "winget",
            Manager::BrewCask | Manager::Brew => "Homebrew",
            Manager::Flatpak => "Flatpak",
            Manager::Apt => "apt",
            Manager::Snap => "snap",
        }
    }

    /// What has to be on this computer for the manager to work.
    fn program(self) -> &'static str {
        match self {
            Manager::Winget => "winget",
            Manager::BrewCask | Manager::Brew => "brew",
            Manager::Flatpak => "flatpak",
            Manager::Apt => "apt-get",
            Manager::Snap => "snap",
        }
    }

    /// The program and arguments that tell whether `pkg` is installed.
    fn query(self, pkg: &str) -> (&'static str, Vec<&str>) {
        match self {
            Manager::Apt => ("dpkg-query", vec!["-W", "-f=${Status}", pkg]),
            Manager::Snap => ("snap", vec!["list", pkg]),
            m => (m.program(), m.is_installed_args(pkg)),
        }
    }

    fn is_installed_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec!["list", "--id", pkg, "--exact", "--accept-source-agreements"],
            Manager::BrewCask => vec!["list", "--cask", pkg],
            Manager::Brew => vec!["list", "--formula", pkg],
            Manager::Flatpak => vec!["info", pkg],
            Manager::Apt | Manager::Snap => vec![],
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
            Manager::Apt | Manager::Snap => vec![],
        }
    }

    fn uninstall_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec!["uninstall", "--id", pkg, "--exact", "--silent"],
            Manager::BrewCask => vec!["uninstall", "--cask", pkg],
            Manager::Brew => vec!["uninstall", "--formula", pkg],
            Manager::Flatpak => vec!["uninstall", "--user", "-y", "--noninteractive", pkg],
            Manager::Apt | Manager::Snap => vec![],
        }
    }

    fn password_note(self) -> &'static str {
        if self.helper_name().is_some() {
            " (asks for your password)"
        } else {
            ""
        }
    }

    fn helper_name(self) -> Option<&'static str> {
        match self {
            Manager::Apt => Some("apt"),
            Manager::Snap => Some("snap"),
            _ => None,
        }
    }
}

/// Homebrew's official installer package, signed and notarized.
const HOMEBREW_PKG: &str = "https://github.com/Homebrew/brew/releases/latest/download/Homebrew.pkg";

pub struct Packages {
    /// Held while a package manager is set up, so two installs don't both set it up.
    setup: std::sync::Mutex<()>,
    os: Os,
    shell: Arc<dyn Shell>,
    catalog: BTreeMap<String, CatalogApp>,
    /// The agent binary, whose `helper` subcommand installs system packages as root.
    helper: Option<std::path::PathBuf>,
}

impl Packages {
    pub fn new(os: Os, shell: Arc<dyn Shell>, catalog: BTreeMap<String, CatalogApp>) -> Self {
        Self {
            setup: std::sync::Mutex::new(()),
            os,
            shell,
            catalog,
            helper: None,
        }
    }

    pub fn with_helper(mut self, helper: Option<std::path::PathBuf>) -> Self {
        self.helper = helper;
        self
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
            Os::Linux => {
                let flatpak = p.flatpak.clone().map(|id| (Manager::Flatpak, id));
                let system = || {
                    p.apt
                        .clone()
                        .filter(|_| self.shell.has("apt-get"))
                        .map(|id| (Manager::Apt, id))
                        .or_else(|| {
                            p.snap
                                .clone()
                                .filter(|_| self.shell.has("snap"))
                                .map(|id| (Manager::Snap, id))
                        })
                };
                // Flatpak needs no password, so it's first when it's here.
                match flatpak {
                    Some(f) if self.shell.has("flatpak") => Some(f),
                    f => system().filter(|_| self.helper.is_some()).or(f),
                }
            }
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
            Err(format!(
                "{} needs apt or snap, which this computer doesn't have",
                app.name
            ))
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
        let (program, args) = m.query(pkg);
        // Not installed when the package manager itself isn't here yet.
        if !self.shell.has(program) {
            return Ok(false);
        }
        let out = self
            .shell
            .run(program, &args)
            .map_err(|e| failed(format!("couldn't run {program}: {e}")))?;
        Ok(out.success
            && match m {
                // winget exits 0 even with no match on some versions; it prints the id when found.
                Manager::Winget => out.stdout.contains(pkg),
                Manager::Apt => out.stdout.contains("install ok installed"),
                _ => true,
            })
    }

    /// Whether Slipstra will set up `m` itself before using it.
    fn sets_up(&self, m: Manager) -> bool {
        matches!(m, Manager::Brew | Manager::BrewCask)
            && self.os == Os::Macos
            && !self.shell.has(m.program())
    }

    /// Set up the package manager when it's missing and Slipstra knows how.
    fn ensure(&self, m: Manager) -> Result<()> {
        let _one = self.setup.lock().unwrap_or_else(|e| e.into_inner());
        if self.sets_up(m) {
            self.setup_homebrew()?;
        }
        Ok(())
    }

    /// Download Homebrew's installer package, check that Gatekeeper accepts it (signed and
    /// notarized), and install it with macOS's admin password prompt.
    fn setup_homebrew(&self) -> Result<()> {
        let dir = std::env::temp_dir().join(format!("slipstra-homebrew-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pkg = dir.join("Homebrew.pkg");
        let path = pkg.display().to_string();
        if path.contains('"') {
            return Err(failed("the temporary folder's path can't be used"));
        }
        // As an AppleScript string: backslashes escaped.
        let script_path = path.replace('\\', "\\\\");
        let result = (|| {
            self.shell.run_ok(
                "curl",
                &["-fsSL", "--retry", "2", "-o", &path, HOMEBREW_PKG],
            )?;
            self.shell
                .run_ok("spctl", &["--assess", "--type", "install", &path])
                .map_err(|_| failed("the Homebrew installer didn't pass Gatekeeper's check"))?;
            let script = format!(
                "do shell script \"/usr/sbin/installer -pkg \" & quoted form of \"{script_path}\" & \" -target /\" with administrator privileges with prompt \"Slipstra is setting up Homebrew to install your apps.\""
            );
            self.shell
                .run_ok("osascript", &["-e", &script])
                .map_err(|e| failed(format!("Homebrew wasn't set up: {e}")))
                .map(drop)
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// Run `install` or `remove` for the item's app: directly, or through the helper.
    fn change(&self, item: &Item, m: Manager, pkg: &str, install: bool) -> Result<()> {
        if install {
            self.ensure(m)?;
        }
        let Some(manager) = m.helper_name() else {
            let args = if install {
                m.install_args(pkg)
            } else {
                m.uninstall_args(pkg)
            };
            return self.shell.run_ok(m.program(), &args).map(drop);
        };
        let helper = self
            .helper
            .as_ref()
            .ok_or_else(|| failed("the admin helper isn't available"))?;
        let app = self.target(item).map_err(failed)?;
        let exe = helper.display().to_string();
        let action = if install { "install" } else { "remove" };
        self.shell
            .run_ok("pkexec", &[&exe, "helper", action, manager, &app.id])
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
            (Ok(t), Ok((m, _))) if t.name != name => format!(
                "install {} instead of {name}, with {}{}",
                t.name,
                m.label(),
                m.password_note()
            ),
            (_, Ok((m, _))) if self.sets_up(m) => {
                format!("install {name} with Homebrew (sets up Homebrew first, asks for your password once)")
            }
            (_, Ok((m, _))) => format!("install {name} with {}{}", m.label(), m.password_note()),
            _ => format!("install {name}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        let (m, _) = self.choose(item)?;
        if !self.shell.has(m.program()) && !self.sets_up(m) {
            return Err(format!("{} isn't installed on this computer", m.label()));
        }
        if m.helper_name().is_some() && !self.shell.has("pkexec") {
            return Err("installing this needs admin rights, and pkexec isn't here".into());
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
        self.change(item, m, &pkg, true)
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
            (false, true) => self.change(item, m, &pkg, false),
            (true, false) => self.change(item, m, &pkg, true),
            _ => Ok(()),
        }
    }
}
