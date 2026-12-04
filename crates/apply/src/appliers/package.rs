//! App installs through each OS's package manager, using the catalog.
//!
//! Item id `app:<catalog id>`. Without admin rights the agent uses winget (Windows),
//! Homebrew (macOS) and Flatpak per user (Linux). On Linux, Flatpak comes first because it
//! needs no password: when it's missing, the agent installs it with the system's package
//! manager (one password prompt) and adds Flathub for the user. Apps with no Flatpak use
//! apt, pacman or snap through the elevated helper: `pkexec slipstra-agent helper install
//! pacman <catalog id>`, which shows the system's password prompt and only installs packages
//! the catalog lists. Last comes the AUR, built by paru or yay as the person, with pkexec
//! for the final install.
//!
//! A Mac without Homebrew gets it set up on the first install: the agent downloads
//! Homebrew's signed installer package, checks it with Gatekeeper, and installs it with
//! macOS's own admin password prompt, once.
//!
//! On Windows, winget comes with App Installer. A new Windows account can be missing it
//! until the Store gets round to registering it, so the agent registers it itself
//! (`Add-AppxPackage -RegisterByFamilyName`), which needs no admin rights.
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
    /// Through the elevated helper.
    Pacman,
    /// Built by paru or yay as the person, which use pkexec to install.
    Aur,
}

/// Flathub, added per user so Flatpak installs need no password.
const FLATHUB: &str = "https://dl.flathub.org/repo/flathub.flatpakrepo";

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
            Manager::Pacman => "pacman",
            Manager::Aur => "the AUR",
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
            Manager::Pacman => "pacman",
            // Either helper works; `aur_program` picks the one that's here.
            Manager::Aur => "paru",
        }
    }

    /// The program and arguments that tell whether `pkg` is installed.
    fn query(self, pkg: &str) -> (&'static str, Vec<&str>) {
        match self {
            Manager::Apt => ("dpkg-query", vec!["-W", "-f=${Status}", pkg]),
            Manager::Snap => ("snap", vec!["list", pkg]),
            Manager::Pacman | Manager::Aur => ("pacman", vec!["-Q", pkg]),
            m => (m.program(), m.is_installed_args(pkg)),
        }
    }

    fn is_installed_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec!["list", "--id", pkg, "--exact", "--accept-source-agreements"],
            Manager::BrewCask => vec!["list", "--cask", pkg],
            Manager::Brew => vec!["list", "--formula", pkg],
            Manager::Flatpak => vec!["info", pkg],
            _ => vec![],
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
            _ => vec![],
        }
    }

    fn uninstall_args(self, pkg: &str) -> Vec<&str> {
        match self {
            Manager::Winget => vec!["uninstall", "--id", pkg, "--exact", "--silent"],
            Manager::BrewCask => vec!["uninstall", "--cask", pkg],
            Manager::Brew => vec!["uninstall", "--formula", pkg],
            Manager::Flatpak => vec!["uninstall", "--user", "-y", "--noninteractive", pkg],
            _ => vec![],
        }
    }

    fn password_note(self) -> &'static str {
        if self.helper_name().is_some() || self == Manager::Aur {
            " (asks for your password)"
        } else {
            ""
        }
    }

    /// The catalog's key for this manager's packages.
    pub fn key(self) -> &'static str {
        match self {
            Manager::Winget => "winget",
            Manager::BrewCask => "brew_cask",
            Manager::Brew => "brew",
            Manager::Flatpak => "flatpak",
            Manager::Apt => "apt",
            Manager::Snap => "snap",
            Manager::Pacman => "pacman",
            Manager::Aur => "aur",
        }
    }

    fn helper_name(self) -> Option<&'static str> {
        match self {
            Manager::Apt => Some("apt"),
            Manager::Snap => Some("snap"),
            Manager::Pacman => Some("pacman"),
            _ => None,
        }
    }
}

/// App Installer, which brings winget.
const APP_INSTALLER: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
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
    /// The home folder, where Flatpak apps get linked into the app menu.
    home: Option<std::path::PathBuf>,
    /// Whether Flatpak and the user's Flathub are ready, checked once per run.
    flatpak_ready: std::sync::Mutex<bool>,
    /// The data folder, which holds the matches the person checked
    /// (see [`slipstra_catalog::remote::confirmed`]).
    data_dir: Option<std::path::PathBuf>,
    /// Ids of the catalog apps found on this computer however they were installed (an
    /// `.app` in Applications, a menu entry, an Apps & features entry), so an app that's
    /// here already is never installed again by a package manager that didn't install it.
    found: Option<FoundApps>,
    /// The last list `found` gave, reused for a few seconds within one apply.
    found_cache: std::sync::Mutex<Option<(std::time::Instant, Vec<String>)>>,
}

/// Lists the catalog apps found on this computer.
pub type FoundApps = Arc<dyn Fn(&BTreeMap<String, CatalogApp>) -> Vec<String> + Send + Sync>;

/// A generated match that waits for the person to say it's the right app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unchecked {
    pub app_id: String,
    pub app_name: String,
    pub manager: Manager,
    pub package: String,
}

impl Packages {
    pub fn new(os: Os, shell: Arc<dyn Shell>, catalog: BTreeMap<String, CatalogApp>) -> Self {
        Self {
            setup: std::sync::Mutex::new(()),
            os,
            shell,
            catalog,
            helper: None,
            home: None,
            flatpak_ready: std::sync::Mutex::new(false),
            data_dir: None,
            found: None,
            found_cache: std::sync::Mutex::new(None),
        }
    }

    /// Look for apps installed by hand with `found` before asking the package manager.
    pub fn with_found(mut self, found: FoundApps) -> Self {
        self.found = Some(found);
        self
    }

    /// Whether the app this item installs here is on this computer already, by any route.
    pub fn here_already(&self, item: &Item) -> bool {
        match self.target(item) {
            Ok(app) => self.found_ids().contains(&app.id),
            Err(_) => false,
        }
    }

    fn found_ids(&self) -> Vec<String> {
        let Some(found) = &self.found else {
            return vec![];
        };
        let mut cache = self.found_cache.lock().unwrap_or_else(|p| p.into_inner());
        match &*cache {
            Some((at, ids)) if at.elapsed() < std::time::Duration::from_secs(5) => ids.clone(),
            _ => {
                let ids = found(&self.catalog);
                *cache = Some((std::time::Instant::now(), ids.clone()));
                ids
            }
        }
    }

    /// Read the matches the person checked from `data_dir`.
    pub fn with_data_dir(mut self, data_dir: Option<std::path::PathBuf>) -> Self {
        self.data_dir = data_dir;
        self
    }

    /// Whether `pkg` may be installed for `app` without asking: hand-written and confident
    /// generated matches may; others only once the person has checked them.
    fn trusted(&self, app: &CatalogApp, m: Manager, pkg: &str) -> bool {
        app.confident(m.key())
            || self
                .data_dir
                .as_deref()
                .is_some_and(|d| slipstra_catalog::remote::is_confirmed(d, &app.id, m.key(), pkg))
    }

    /// The match this item waits on, when the only package for it here is an unchecked one.
    pub fn unchecked(&self, item: &Item) -> Option<Unchecked> {
        let app = self.app(item)?;
        if self.package(app).is_some() {
            return None;
        }
        let (manager, package) = self.package_any(app)?;
        Some(Unchecked {
            app_id: app.id.clone(),
            app_name: app.name.clone(),
            manager,
            package,
        })
    }

    pub fn with_home(mut self, home: Option<std::path::PathBuf>) -> Self {
        self.home = home;
        self
    }

    pub fn with_helper(mut self, helper: Option<std::path::PathBuf>) -> Self {
        self.helper = helper;
        self
    }

    fn app(&self, item: &Item) -> Option<&CatalogApp> {
        self.catalog.get(item.id.strip_prefix("app:")?)
    }

    /// The package manager and package id for one catalog app on this OS, leaving out
    /// generated matches the person hasn't checked.
    fn package(&self, app: &CatalogApp) -> Option<(Manager, String)> {
        self.package_where(app, &|m, pkg| self.trusted(app, m, pkg))
    }

    /// Like [`Self::package`], unchecked matches included.
    fn package_any(&self, app: &CatalogApp) -> Option<(Manager, String)> {
        self.package_where(app, &|_, _| true)
    }

    fn package_where(
        &self,
        app: &CatalogApp,
        ok: &dyn Fn(Manager, &str) -> bool,
    ) -> Option<(Manager, String)> {
        let pick =
            |m: Manager, id: &Option<String>| id.clone().filter(|id| ok(m, id)).map(|id| (m, id));
        let p = &app.packages;
        match self.os {
            Os::Windows => pick(Manager::Winget, &p.winget),
            Os::Macos => {
                pick(Manager::BrewCask, &p.brew_cask).or_else(|| pick(Manager::Brew, &p.brew))
            }
            Os::Linux => {
                let flatpak = pick(Manager::Flatpak, &p.flatpak);
                let has = |m: Manager| self.shell.has(m.program());
                let system = [
                    (Manager::Apt, &p.apt),
                    (Manager::Pacman, &p.pacman),
                    (Manager::Snap, &p.snap),
                ]
                .into_iter()
                .filter(|_| self.helper.is_some())
                .find_map(|(m, id)| pick(m, id).filter(|_| has(m)));
                let aur = pick(Manager::Aur, &p.aur).filter(|_| self.aur_program().is_some());
                // Flatpak needs no password, so it's first when it's here or can be set up.
                match flatpak {
                    Some(f) if has(Manager::Flatpak) || self.can_set_up_flatpak() => Some(f),
                    f => system.or(aur).or(f),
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
        if let Some((m, pkg)) = self.package_any(app) {
            return Err(format!(
                "Slipstra isn't sure {pkg} ({}) is {}. Check the match to install it",
                m.label(),
                app.name
            ));
        }
        let p = &app.packages;
        if self.os == Os::Linux && p.aur.is_some() && p.flatpak.is_none() && p.apt.is_none() {
            Err(format!(
                "{} is in the AUR: install paru or yay to get it",
                app.name
            ))
        } else if self.os == Os::Linux
            && (p.apt.is_some() || p.snap.is_some() || p.pacman.is_some())
        {
            Err(format!(
                "{} needs apt, pacman or snap, which this computer doesn't have",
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

    /// paru or yay, whichever is here.
    fn aur_program(&self) -> Option<&'static str> {
        ["paru", "yay"].into_iter().find(|p| self.shell.has(p))
    }

    /// Whether Flatpak can be installed with the system's package manager through the helper.
    fn can_set_up_flatpak(&self) -> bool {
        self.helper.is_some()
            && self.shell.has("pkexec")
            && ["pacman", "apt-get", "dnf"]
                .iter()
                .any(|p| self.shell.has(p))
    }

    /// Before a Flatpak install: install Flatpak itself if it's missing (one password
    /// prompt), and add Flathub for this user, which Flatpak's `--user` installs need even
    /// where the system has Flathub. Done once per run.
    fn ensure_flatpak(&self) -> Result<()> {
        let mut done = self.flatpak_ready.lock().unwrap_or_else(|e| e.into_inner());
        if *done {
            return Ok(());
        }
        if !self.shell.has("flatpak") {
            let helper = self
                .helper
                .as_ref()
                .ok_or_else(|| failed("Flatpak isn't installed and the admin helper isn't here"))?;
            let exe = helper.display().to_string();
            self.shell
                .run_ok("pkexec", &[&exe, "helper", "setup", "flatpak", "flatpak"])
                .map_err(|e| failed(format!("couldn't install Flatpak: {e}")))?;
        }
        self.shell.run_ok(
            "flatpak",
            &[
                "remote-add",
                "--user",
                "--if-not-exists",
                "flathub",
                FLATHUB,
            ],
        )?;
        *done = true;
        Ok(())
    }

    /// Have the desktop's app menu pick up new entries now: KDE caches them (kbuildsycoca),
    /// others read the folder's desktop database.
    fn refresh_menu(&self) {
        if let Some(home) = &self.home {
            let apps = home.join(".local/share/applications").display().to_string();
            if self.shell.has("update-desktop-database") {
                let _ = self.shell.run("update-desktop-database", &[&apps]);
            }
        }
        if let Some(k) = ["kbuildsycoca6", "kbuildsycoca5"]
            .into_iter()
            .find(|k| self.shell.has(k))
        {
            let _ = self.shell.run(k, &[]);
        }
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
        let os = match m {
            Manager::Brew | Manager::BrewCask => Os::Macos,
            Manager::Winget => Os::Windows,
            _ => return false,
        };
        self.os == os && !self.shell.has(m.program())
    }

    /// Set up the package manager when it's missing and Slipstra knows how.
    fn ensure(&self, m: Manager) -> Result<()> {
        let _one = self.setup.lock().unwrap_or_else(|e| e.into_inner());
        match m {
            _ if !self.sets_up(m) => Ok(()),
            Manager::Winget => self.register_app_installer(),
            _ => self.setup_homebrew(),
        }
    }

    /// Register App Installer, which brings winget, when it isn't registered for this
    /// account yet. Needs no admin rights.
    fn register_app_installer(&self) -> Result<()> {
        let script = format!(
            "Add-AppxPackage -RegisterByFamilyName -MainPackage {APP_INSTALLER} -ErrorAction Stop"
        );
        self.shell
            .run_ok(
                "powershell",
                &["-NoProfile", "-NonInteractive", "-Command", &script],
            )
            .map_err(|e| failed(format!("couldn't set up winget: {e}")))
            .map(drop)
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
        if m == Manager::Flatpak && install {
            self.ensure_flatpak()?;
        }
        if m == Manager::Aur {
            let program = self
                .aur_program()
                .ok_or_else(|| failed("paru or yay isn't installed"))?;
            if !valid_system_package(pkg) {
                return Err(failed(format!("{pkg} isn't a package name")));
            }
            let args: Vec<&str> = match (program, install) {
                ("paru", true) => vec![
                    "-S",
                    "--needed",
                    "--noconfirm",
                    "--skipreview",
                    "--sudo",
                    "pkexec",
                    pkg,
                ],
                (_, true) => vec![
                    "-S",
                    "--needed",
                    "--noconfirm",
                    "--answerdiff",
                    "None",
                    "--answerclean",
                    "None",
                    "--sudo",
                    "pkexec",
                    pkg,
                ],
                (_, false) => vec!["-R", "--noconfirm", "--sudo", "pkexec", pkg],
            };
            return self.shell.run_ok(program, &args).map(drop);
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
        let mut args = vec![exe.as_str(), "helper", action, manager, app.id.as_str()];
        // The helper finds generated apps in the signed copy in the data folder.
        let dir = self.data_dir.as_ref().map(|d| d.display().to_string());
        if let Some(dir) = dir.as_deref().filter(|_| app.generated) {
            args.extend(["--data-dir", dir]);
        }
        self.shell.run_ok("pkexec", &args).map(drop)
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
            (_, Ok((Manager::Flatpak, _))) if !self.shell.has("flatpak") => format!(
                "install {name} with Flatpak (sets up Flatpak first, asks for your password once)"
            ),
            (_, Ok((m @ (Manager::Brew | Manager::BrewCask), _))) if self.sets_up(m) => {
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
        let here = match m {
            Manager::Aur => self.aur_program().is_some(),
            Manager::Flatpak => self.shell.has("flatpak") || self.can_set_up_flatpak(),
            m => self.shell.has(m.program()) || self.sets_up(m),
        };
        if !here {
            return Err(format!("{} isn't installed on this computer", m.label()));
        }
        if (m.helper_name().is_some() || m == Manager::Aur) && !self.shell.has("pkexec") {
            return Err("installing this needs admin rights, and pkexec isn't here".into());
        }
        Ok(())
    }

    fn already_here(&self, item: &Item) -> bool {
        self.here_already(item)
    }

    fn gone(&self, item: &Item) -> bool {
        // Without a look at the system (installed apps, menu entries, commands) there's no
        // telling: a package manager alone doesn't know apps installed by hand.
        if self.found.is_none() || self.here_already(item) {
            return false;
        }
        match self.choose(item) {
            Ok((m, pkg)) => matches!(self.installed(m, &pkg), Ok(false)),
            Err(_) => false,
        }
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        if self.here_already(item) {
            // Never undone by uninstalling: Slipstra didn't install it.
            return Ok(json!({ "installed": true }));
        }
        match self.choose(item) {
            Ok((m, pkg)) => Ok(json!({ "installed": self.installed(m, &pkg)? })),
            // Removal of an app with no package here needs no snapshot.
            Err(_) => Ok(Value::Null),
        }
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let (m, pkg) = self.resolved(item)?;
        if self.here_already(item) || self.installed(m, &pkg)? {
            return Ok(());
        }
        self.change(item, m, &pkg, true)?;
        if m == Manager::Flatpak && self.shell.has("flatpak") {
            // Don't report an install that didn't happen.
            if !self.installed(m, &pkg)? {
                return Err(failed(format!(
                    "Flatpak finished, but {pkg} isn't installed for this user"
                )));
            }
            if let Some(home) = &self.home {
                link_flatpak_exports(home);
            }
            self.refresh_menu();
        }
        Ok(())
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

/// Link the menu entries and icons Flatpak exports for the user into the folders every desktop
/// reads. Flatpak's own export folder only joins the menu once the session's XDG_DATA_DIRS
/// has it, which needs a new login after Flatpak is first installed. Existing files are left
/// alone; a link to an entry Flatpak removed later is just ignored by the menu.
pub fn link_flatpak_exports(home: &std::path::Path) {
    let exports = home.join(".local/share/flatpak/exports/share");
    let share = home.join(".local/share");
    link_tree(&exports.join("applications"), &share.join("applications"));
    link_tree(&exports.join("icons"), &share.join("icons"));
}

fn link_tree(from: &std::path::Path, to: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for e in entries.flatten() {
        let src = e.path();
        let dst = to.join(e.file_name());
        if src.is_dir() {
            link_tree(&src, &dst);
        } else if std::fs::symlink_metadata(&dst).is_err() {
            let _ = std::fs::create_dir_all(to);
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(&src, &dst);
        }
    }
}
