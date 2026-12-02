//! Cross-OS app catalog loaded from `catalog/apps/*.yaml`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packages {
    pub winget: Option<String>,
    pub brew: Option<String>,
    pub brew_cask: Option<String>,
    pub flatpak: Option<String>,
    pub apt: Option<String>,
    pub snap: Option<String>,
}

impl Packages {
    fn is_empty(&self) -> bool {
        *self == Packages::default()
    }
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

/// Find the catalog app for a name from an installed-app list.
pub fn find_by_name<'a>(
    catalog: &'a BTreeMap<String, CatalogApp>,
    installed_name: &str,
) -> Option<&'a CatalogApp> {
    let wanted = normalize(installed_name);
    if wanted.is_empty() {
        return None;
    }
    catalog.values().find(|app| {
        std::iter::once(&app.name)
            .chain(&app.aliases)
            .any(|n| normalize(n) == wanted)
    })
}

/// The catalog built into this binary from `catalog/apps` at compile time.
pub fn builtin() -> BTreeMap<String, CatalogApp> {
    BUILTIN
        .iter()
        .map(|(file, text)| {
            let app = parse(file, text).expect("catalog is validated by tests at build time");
            (app.id.clone(), app)
        })
        .collect()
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
    if app.packages.brew.is_some() && app.packages.brew_cask.is_some() {
        return Err(invalid("use either brew or brew_cask, not both"));
    }
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_catalog_is_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/apps");
        let catalog = load(&dir).unwrap();
        assert!(catalog.len() >= 25);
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
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("slipstra-catalog-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}
