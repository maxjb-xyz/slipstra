//! Cross-OS app catalog loaded from `catalog/apps/*.yaml`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

pub mod games;
pub mod remote;

/// At or above this confidence a generated match installs without asking; below it, the
/// person has to say it's the right app first. Hand-written apps are always sure.
pub const CONFIDENT: u8 = 80;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packages {
    pub winget: Option<String>,
    pub brew: Option<String>,
    pub brew_cask: Option<String>,
    pub flatpak: Option<String>,
    pub apt: Option<String>,
    pub snap: Option<String>,
    /// Arch Linux's own repositories.
    pub pacman: Option<String>,
    /// The Arch User Repository, built with paru or yay when one is installed.
    pub aur: Option<String>,
}

impl Packages {
    fn is_empty(&self) -> bool {
        *self == Packages::default()
    }
}

/// Per-OS values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerOs<T> {
    pub windows: Option<T>,
    pub macos: Option<T>,
    pub linux: Option<T>,
}

impl<T> PerOs<T> {
    pub fn get(&self, os: slipstra_core::Os) -> Option<&T> {
        match os {
            slipstra_core::Os::Windows => self.windows.as_ref(),
            slipstra_core::Os::Macos => self.macos.as_ref(),
            slipstra_core::Os::Linux => self.linux.as_ref(),
        }
    }

    pub fn values(&self) -> impl Iterator<Item = &T> {
        [&self.windows, &self.macos, &self.linux]
            .into_iter()
            .flatten()
    }
}

/// One or more paths, most likely first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Paths {
    One(String),
    Many(Vec<String>),
}

impl Paths {
    pub fn all(&self) -> Vec<&str> {
        match self {
            Paths::One(p) => vec![p.as_str()],
            Paths::Many(v) => v.iter().map(String::as_str).collect(),
        }
    }
}

/// A settings file of the app that means the same on every OS, e.g. VS Code's
/// `settings.json`. Paths are relative to the home folder.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    /// A short name for the file, unique within the app, e.g. `settings.json`.
    pub file: String,
    #[serde(flatten)]
    pub paths: PerOs<Paths>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogApp {
    pub id: String,
    pub name: String,
    /// Other names the app shows up as in installed-app lists.
    #[serde(default)]
    pub aliases: Vec<String>,
    pub packages: Packages,
    /// Command-line programs that show the app is installed, e.g. `rg` for ripgrep.
    #[serde(default)]
    pub commands: Vec<String>,
    /// The catalog app to install instead on an OS this one has no package for, e.g.
    /// CotEditor on macOS for Notepad++.
    #[serde(default)]
    pub alternatives: PerOs<String>,
    /// Settings files that carry across computers.
    #[serde(default)]
    pub configs: Vec<ConfigFile>,
    /// What the person still has to do after the app installs on a new computer, when it
    /// needs their account: "Sign in to your account", "Link it from Signal on your phone".
    /// Sign-ins never travel; the post-Move brief lists these with a button to open the app.
    #[serde(default)]
    pub sign_in: Option<String>,
    /// macOS `.app` bundle names that show the app is installed, e.g. "Firefox.app".
    #[serde(default)]
    pub bundles: Vec<String>,
    /// The app's website, shown when someone checks a generated match.
    #[serde(default)]
    pub homepage: Option<String>,
    /// For apps from the generated catalog: how sure the matcher is of each package, in
    /// percent, by package key (`winget`, `flatpak`, ...). Missing means sure, as for
    /// hand-written apps.
    #[serde(skip)]
    pub confidence: BTreeMap<String, u8>,
    /// Whether the app comes from the generated catalog rather than `catalog/apps`.
    #[serde(skip)]
    pub generated: bool,
}

impl CatalogApp {
    /// Whether the package under `key` (`winget`, `brew_cask`, ...) can be installed without
    /// the person checking the match first.
    pub fn confident(&self, key: &str) -> bool {
        self.confidence.get(key).map_or(true, |c| *c >= CONFIDENT)
    }

    /// The package for each package key that has one.
    pub fn package_list(&self) -> Vec<(&'static str, &str)> {
        let p = &self.packages;
        [
            ("winget", &p.winget),
            ("brew", &p.brew),
            ("brew_cask", &p.brew_cask),
            ("flatpak", &p.flatpak),
            ("apt", &p.apt),
            ("snap", &p.snap),
            ("pacman", &p.pacman),
            ("aur", &p.aur),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.as_deref().map(|v| (k, v)))
        .collect()
    }

    /// Whether the app has a package Slipstra can install on `os`. On Linux, any of the
    /// package managers counts; which one this computer has is decided when installing.
    pub fn installable_on(&self, os: slipstra_core::Os) -> bool {
        let p = &self.packages;
        match os {
            slipstra_core::Os::Windows => p.winget.is_some(),
            slipstra_core::Os::Macos => p.brew_cask.is_some() || p.brew.is_some(),
            slipstra_core::Os::Linux => {
                p.flatpak.is_some()
                    || p.apt.is_some()
                    || p.snap.is_some()
                    || p.pacman.is_some()
                    || p.aur.is_some()
            }
        }
    }
}

/// A relative path inside the home folder, with no way out of it.
pub fn plain_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('~')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("{file}: {source}")]
    Parse {
        file: String,
        source: serde_yaml::Error,
    },
    #[error("{file}: {problem}")]
    Invalid { file: String, problem: String },
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Load and validate every `*.yaml` file in `dir`, keyed by id.
pub fn load(dir: &Path) -> Result<BTreeMap<String, CatalogApp>, CatalogError> {
    let mut out = BTreeMap::new();
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .collect();
    paths.sort();
    for path in paths {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let app = parse(&file, &std::fs::read_to_string(&path)?)?;
        out.insert(app.id.clone(), app);
    }
    Ok(out)
}

include!(concat!(env!("OUT_DIR"), "/builtin.rs"));

/// Lowercase letters and digits only, after dropping parenthesized parts and version-like
/// words: "Python 3.12.1 (64-bit)" and "python" both become "python".
pub fn normalize(name: &str) -> String {
    let mut out = String::new();
    let mut depth = 0u32;
    let mut cleaned = String::new();
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => cleaned.push(c),
            _ => {}
        }
    }
    for word in cleaned.split_whitespace() {
        let versionish = word.chars().any(|c| c.is_ascii_digit())
            && word
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | 'x' | 'v'));
        if versionish || word.eq_ignore_ascii_case("x64") || word.eq_ignore_ascii_case("x86") {
            continue;
        }
        out.extend(
            word.chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase()),
        );
    }
    out
}

/// The catalog app a command on PATH belongs to.
pub fn find_by_command<'a>(
    catalog: &'a BTreeMap<String, CatalogApp>,
    command: &str,
) -> Option<&'a CatalogApp> {
    catalog
        .values()
        .find(|app| app.commands.iter().any(|c| c == command))
}

/// Find the catalog app for a name from an installed-app list. Hand-written apps match
/// first. A generated app matches only when no other generated app has that name too, and
/// only by a name of at least three letters: generic names like "Notes" belong to many apps.
pub fn find_by_name<'a>(
    catalog: &'a BTreeMap<String, CatalogApp>,
    installed_name: &str,
) -> Option<&'a CatalogApp> {
    let wanted = normalize(installed_name);
    if wanted.is_empty() {
        return None;
    }
    let named = |app: &&CatalogApp| {
        std::iter::once(&app.name)
            .chain(&app.aliases)
            .any(|n| normalize(n) == wanted)
    };
    if let Some(app) = catalog.values().filter(|a| !a.generated).find(named) {
        return Some(app);
    }
    if wanted.len() < 3 {
        return None;
    }
    let mut generated = catalog.values().filter(|a| a.generated).filter(named);
    match (generated.next(), generated.next()) {
        (Some(app), None) => Some(app),
        _ => None,
    }
}

/// The catalog app that installed a macOS bundle, by its `.app` name ("Firefox.app").
pub fn find_by_bundle<'a>(
    catalog: &'a BTreeMap<String, CatalogApp>,
    bundle: &str,
) -> Option<&'a CatalogApp> {
    let mut found = catalog
        .values()
        .filter(|a| a.bundles.iter().any(|b| b == bundle));
    match (found.next(), found.next()) {
        (Some(app), None) => Some(app),
        _ => None,
    }
}

/// The catalog app a Flatpak id belongs to.
pub fn find_by_flatpak<'a>(
    catalog: &'a BTreeMap<String, CatalogApp>,
    flatpak_id: &str,
) -> Option<&'a CatalogApp> {
    catalog
        .values()
        .find(|a| a.packages.flatpak.as_deref() == Some(flatpak_id))
}

/// The catalog in use: the built-in apps, plus the generated catalog once the agent has a
/// verified copy (see [`remote`]).
pub fn current() -> BTreeMap<String, CatalogApp> {
    remote::current()
}

/// The catalog built into this binary from `catalog/apps` at compile time.
pub fn builtin() -> BTreeMap<String, CatalogApp> {
    // Parsed once: this is asked for on every scan, plan and page load.
    static PARSED: std::sync::OnceLock<BTreeMap<String, CatalogApp>> = std::sync::OnceLock::new();
    PARSED
        .get_or_init(|| {
            BUILTIN
                .iter()
                .map(|(file, text)| {
                    let app =
                        parse(file, text).expect("catalog is validated by tests at build time");
                    (app.id.clone(), app)
                })
                .collect()
        })
        .clone()
}

/// Parse and validate one catalog file.
pub fn parse(file: &str, text: &str) -> Result<CatalogApp, CatalogError> {
    let app: CatalogApp = serde_yaml::from_str(text).map_err(|source| CatalogError::Parse {
        file: file.into(),
        source,
    })?;
    let invalid = |problem: &str| CatalogError::Invalid {
        file: file.into(),
        problem: problem.into(),
    };
    if file != format!("{}.yaml", app.id) {
        return Err(invalid("file name must be <id>.yaml"));
    }
    if !app
        .id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(invalid("id must be lowercase letters, digits and dashes"));
    }
    if app.packages.is_empty() {
        return Err(invalid("needs at least one package"));
    }
    let system = [&app.packages.apt, &app.packages.snap];
    if !system.iter().filter_map(|p| p.as_deref()).all(|p| {
        let mut c = p.chars();
        c.next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && c.all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '+' | '-')
            })
    }) {
        return Err(invalid("apt and snap packages must be plain package names"));
    }
    if app.packages.brew.is_some() && app.packages.brew_cask.is_some() {
        return Err(invalid("use either brew or brew_cask, not both"));
    }
    let mut files = std::collections::BTreeSet::new();
    for c in &app.configs {
        if !files.insert(c.file.as_str()) || c.file.contains('/') || c.file.is_empty() {
            return Err(invalid("config file names must be unique plain names"));
        }
        let paths: Vec<&str> = c.paths.values().flat_map(Paths::all).collect();
        if paths.is_empty() || !paths.iter().all(|p| plain_relative(p)) {
            return Err(invalid(
                "config paths must be relative to home, with forward slashes",
            ));
        }
    }
    Ok(app)
}

/// Check that every alternative names an app in the catalog that installs on that OS.
pub fn check_alternatives(catalog: &BTreeMap<String, CatalogApp>) -> Result<(), String> {
    use slipstra_core::Os;
    for app in catalog.values() {
        for os in [Os::Windows, Os::Macos, Os::Linux] {
            if let Some(alt) = app.alternatives.get(os) {
                match catalog.get(alt) {
                    Some(a) if a.installable_on(os) => {}
                    _ => {
                        return Err(format!(
                            "{}: alternative {alt} doesn't install on {os:?}",
                            app.id
                        ))
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_catalog_is_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/apps");
        let catalog = load(&dir).unwrap();
        assert!(catalog.len() >= 25);
        check_alternatives(&catalog).unwrap();
        assert_eq!(builtin(), catalog);
        assert_eq!(
            catalog["vscode"].packages.winget.as_deref(),
            Some("Microsoft.VisualStudioCode")
        );
    }

    #[test]
    fn matches_installed_names() {
        let c = builtin();
        let id = |n: &str| find_by_name(&c, n).map(|a| a.id.as_str());
        assert_eq!(id("Visual Studio Code"), Some("vscode"));
        assert_eq!(id("Code"), Some("vscode"));
        assert_eq!(id("Python 3.12.1 (64-bit)"), Some("python"));
        assert_eq!(id("PowerShell 7-x64"), Some("powershell"));
        assert_eq!(id("Google Chrome"), Some("google-chrome"));
        assert_eq!(id("zoom.us"), Some("zoom"));
        assert_eq!(id("Python Launcher"), None);
        assert_eq!(id("Some Random App"), None);
        assert_eq!(id(""), None);
    }

    #[test]
    fn rejects_bad_entries() {
        let dir = tempfile_dir();
        std::fs::write(
            dir.join("a.yaml"),
            "id: b\nname: B\npackages:\n  winget: X\n",
        )
        .unwrap();
        assert!(matches!(load(&dir), Err(CatalogError::Invalid { .. })));
        std::fs::write(dir.join("a.yaml"), "id: a\nname: A\npackages: {}\n").unwrap();
        assert!(matches!(load(&dir), Err(CatalogError::Invalid { .. })));
        std::fs::write(
            dir.join("a.yaml"),
            "id: a\nname: A\npackages:\n  choco: X\n",
        )
        .unwrap();
        assert!(matches!(load(&dir), Err(CatalogError::Parse { .. })));
        for bad in ["/etc/passwd", "../x", "C:/x", "a\\\\b", "a//b"] {
            let text = format!(
                "id: a\nname: A\npackages:\n  winget: X\nconfigs:\n  - file: f\n    windows: '{bad}'\n"
            );
            assert!(parse("a.yaml", &text).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn alternatives_must_install_there() {
        let a = parse(
            "a.yaml",
            "id: a\nname: A\npackages:\n  winget: X\nalternatives:\n  macos: b\n",
        )
        .unwrap();
        let b_win = parse("b.yaml", "id: b\nname: B\npackages:\n  winget: Y\n").unwrap();
        let b_mac = parse("b.yaml", "id: b\nname: B\npackages:\n  brew_cask: y\n").unwrap();
        let mut c = BTreeMap::from([("a".to_string(), a)]);
        assert!(check_alternatives(&c).is_err(), "b is missing");
        c.insert("b".into(), b_win);
        assert!(
            check_alternatives(&c).is_err(),
            "b doesn't install on macOS"
        );
        c.insert("b".into(), b_mac);
        check_alternatives(&c).unwrap();
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("slipstra-catalog-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
