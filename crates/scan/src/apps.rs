//! Installed applications.

use crate::FoundApp;

/// Apps installed on this machine.
pub fn installed() -> Vec<FoundApp> {
    imp::installed()
}

#[cfg(target_os = "macos")]
mod imp {
    use crate::FoundApp;
    use std::path::Path;

    pub fn installed() -> Vec<FoundApp> {
        let mut out = super::bundles_in(Path::new("/Applications"));
        if let Some(home) = std::env::var_os("HOME") {
            out.extend(super::bundles_in(&Path::new(&home).join("Applications")));
        }
        out
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use crate::FoundApp;
    use std::path::PathBuf;

    pub fn installed() -> Vec<FoundApp> {
        let mut dirs = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        ];
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            dirs.push(home.join(".local/share/applications"));
            dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
        }
        dirs.iter()
            .flat_map(|d| super::desktop_entries_in(d))
            .collect()
    }
}

#[cfg(windows)]
mod imp {
    use crate::FoundApp;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    const UNINSTALL: &[&str] = &[
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];

    pub fn installed() -> Vec<FoundApp> {
        let mut out = Vec::new();
        for (hive, hive_name) in [(HKEY_LOCAL_MACHINE, "HKLM"), (HKEY_CURRENT_USER, "HKCU")] {
            let root = RegKey::predef(hive);
            for path in UNINSTALL {
                let Ok(key) = root.open_subkey(path) else {
                    continue;
                };
                for sub in key.enum_keys().flatten() {
                    let Ok(app) = key.open_subkey(&sub) else {
                        continue;
                    };
                    let Ok(name) = app.get_value::<String, _>("DisplayName") else {
                        continue;
                    };
                    // Skip updates and components that hide themselves from Apps & features.
                    if app.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1
                        || app.get_value::<String, _>("ParentKeyName").is_ok()
                    {
                        continue;
                    }
                    out.push(FoundApp {
                        name,
                        version: app.get_value("DisplayVersion").ok(),
                        source: format!(r"{hive_name}\{path}\{sub}"),
                    });
                }
            }
        }
        out
    }
}

/// `.app` bundles directly inside `dir`.
#[allow(dead_code)]
fn bundles_in(dir: &std::path::Path) -> Vec<FoundApp> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "app"))
        .filter_map(|p| {
            Some(FoundApp {
                name: p.file_stem()?.to_string_lossy().into_owned(),
                version: None,
                source: p.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// Visible applications from freedesktop `.desktop` files in `dir`.
#[allow(dead_code)]
fn desktop_entries_in(dir: &std::path::Path) -> Vec<FoundApp> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let name = parse_desktop_entry(&text)?;
            Some(FoundApp {
                name,
                version: None,
                source: p.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// The `Name` of a visible `Type=Application` entry, or `None` if it should be skipped.
fn parse_desktop_entry(text: &str) -> Option<String> {
    let mut in_main = false;
    let (mut name, mut is_app, mut hidden) = (None, false, false);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        match line.split_once('=') {
            Some(("Name", v)) => name = Some(v.trim().to_string()),
            Some(("Type", v)) => is_app = v.trim() == "Application",
            Some(("NoDisplay" | "Hidden", v)) if v.trim() == "true" => hidden = true,
            _ => {}
        }
    }
    name.filter(|_| is_app && !hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_visible_desktop_entry() {
        let text = "[Desktop Entry]\nType=Application\nName=Firefox\nName[de]=Feuerfuchs\n\n[Desktop Action new]\nName=New Window\n";
        assert_eq!(parse_desktop_entry(text).as_deref(), Some("Firefox"));
    }

    #[test]
    fn skips_hidden_and_non_apps() {
        assert_eq!(
            parse_desktop_entry("[Desktop Entry]\nType=Application\nName=X\nNoDisplay=true\n"),
            None
        );
        assert_eq!(
            parse_desktop_entry("[Desktop Entry]\nType=Link\nName=X\n"),
            None
        );
    }

    #[test]
    fn reads_desktop_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.desktop"),
            "[Desktop Entry]\nType=Application\nName=Alpha\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignore").unwrap();
        let apps = desktop_entries_in(dir.path());
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Alpha");
    }

    #[test]
    fn reads_app_bundles() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Safari.app")).unwrap();
        std::fs::create_dir(dir.path().join("Utilities")).unwrap();
        let apps = bundles_in(dir.path());
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Safari");
    }
}
