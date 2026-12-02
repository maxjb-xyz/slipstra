//! Real app icons, taken from this computer, for the app's tables.
//!
//! Each installed app the catalog knows gets its icon read from the operating system once and
//! cached as a PNG (or SVG on Linux) in the app's cache folder. The page receives them as data
//! URLs keyed by catalog id, and falls back to the catalog's brand mark for apps that aren't
//! installed here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use slipstra_scan::FoundApp;

/// Catalog id to a data URL, for every installed app whose icon could be read.
pub fn app_icons(cache: &Path) -> BTreeMap<String, String> {
    let dir = cache.join("app-icons");
    let _ = std::fs::create_dir_all(&dir);
    let catalog = slipstra_catalog::builtin();
    let mut found: BTreeMap<String, FoundApp> = BTreeMap::new();
    for app in slipstra_scan::apps::installed() {
        if let Some(c) = slipstra_catalog::find_by_name(&catalog, &app.name) {
            found.entry(c.id.clone()).or_insert(app);
        }
    }
    let missing: Vec<(&String, &FoundApp)> = found
        .iter()
        .filter(|(id, _)| cached(&dir, id).is_none())
        .collect();
    imp::extract(&dir, &missing);
    found
        .keys()
        .filter_map(|id| Some((id.clone(), data_url(&cached(&dir, id)?)?)))
        .collect()
}

fn cached(dir: &Path, id: &str) -> Option<PathBuf> {
    ["png", "svg"]
        .iter()
        .map(|ext| dir.join(format!("{id}.{ext}")))
        .find(|p| p.metadata().is_ok_and(|m| m.len() > 0))
}

fn data_url(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mime = if path.extension().is_some_and(|e| e == "svg") {
        "image/svg+xml"
    } else {
        "image/png"
    };
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use slipstra_scan::FoundApp;

    /// The bundle's `.icns`, from `CFBundleIconFile` or the usual `AppIcon.icns`.
    fn icns(bundle: &Path) -> Option<PathBuf> {
        let res = bundle.join("Contents/Resources");
        let named = Command::new("/usr/bin/plutil")
            .args(["-extract", "CFBundleIconFile", "raw", "-o", "-"])
            .arg(bundle.join("Contents/Info.plist"))
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        let mut tries = Vec::new();
        if let Some(n) = named {
            tries.push(res.join(&n));
            tries.push(res.join(format!("{n}.icns")));
        }
        tries.push(res.join("AppIcon.icns"));
        tries.into_iter().find(|p| p.is_file())
    }

    pub fn extract(dir: &Path, apps: &[(&String, &FoundApp)]) {
        for (id, app) in apps {
            let Some(src) = icns(Path::new(&app.source)) else {
                continue;
            };
            let _ = Command::new("/usr/bin/sips")
                .args(["-s", "format", "png", "-Z", "64"])
                .arg(&src)
                .arg("--out")
                .arg(dir.join(format!("{id}.png")))
                .output();
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::path::{Path, PathBuf};

    use slipstra_scan::FoundApp;

    /// The `Icon=` of a desktop entry's main section.
    fn icon_key(desktop: &str) -> Option<String> {
        let mut main = false;
        for line in desktop.lines().map(str::trim) {
            if line.starts_with('[') {
                main = line == "[Desktop Entry]";
            } else if main {
                if let Some(v) = line.strip_prefix("Icon=") {
                    return Some(v.trim().to_string());
                }
            }
        }
        None
    }

    fn roots() -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            roots.push(home.join(".local/share/icons"));
            roots.push(home.join(".local/share/flatpak/exports/share/icons"));
        }
        roots.push("/usr/share/icons".into());
        roots.push("/var/lib/flatpak/exports/share/icons".into());
        roots.push("/var/lib/snapd/desktop/icons".into());
        roots
    }

    /// A themed icon name to a file: hicolor at a good size, then scalable, then pixmaps.
    fn resolve(name: &str) -> Option<PathBuf> {
        let p = Path::new(name);
        if p.is_absolute() {
            return p.is_file().then(|| p.to_path_buf());
        }
        for root in roots() {
            for size in ["128x128", "96x96", "64x64", "256x256", "48x48", "512x512"] {
                let f = root.join(format!("hicolor/{size}/apps/{name}.png"));
                if f.is_file() {
                    return Some(f);
                }
            }
            let f = root.join(format!("hicolor/scalable/apps/{name}.svg"));
            if f.is_file() {
                return Some(f);
            }
            // Snap exports icons flat.
            for ext in ["png", "svg"] {
                let f = root.join(format!("{name}.{ext}"));
                if f.is_file() {
                    return Some(f);
                }
            }
        }
        ["png", "svg", "xpm"]
            .iter()
            .map(|ext| PathBuf::from(format!("/usr/share/pixmaps/{name}.{ext}")))
            .find(|f| f.is_file() && !f.extension().is_some_and(|e| e == "xpm"))
    }

    pub fn extract(dir: &Path, apps: &[(&String, &FoundApp)]) {
        for (id, app) in apps {
            let Some(src) = std::fs::read_to_string(&app.source)
                .ok()
                .and_then(|t| icon_key(&t))
                .and_then(|n| resolve(&n))
            else {
                continue;
            };
            let ext = if src.extension().is_some_and(|e| e == "svg") {
                "svg"
            } else {
                "png"
            };
            let _ = std::fs::copy(&src, dir.join(format!("{id}.{ext}")));
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn reads_the_main_icon_key() {
            let entry =
                "[Desktop Entry]\nName=Firefox\nIcon=firefox\n[Desktop Action new]\nIcon=other\n";
            assert_eq!(super::icon_key(entry).as_deref(), Some("firefox"));
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;

    use slipstra_scan::FoundApp;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// One PowerShell run for every app: read `DisplayIcon` from the app's uninstall key and
    /// save the icon it points at as a PNG.
    pub fn extract(dir: &Path, apps: &[(&String, &FoundApp)]) {
        if apps.is_empty() {
            return;
        }
        let quote = |s: &str| s.replace('\'', "''");
        let mut script = String::from(
            "Add-Type -AssemblyName System.Drawing\n$ErrorActionPreference='SilentlyContinue'\n",
        );
        for (id, app) in apps {
            let key = app
                .source
                .replacen("HKLM\\", "HKEY_LOCAL_MACHINE\\", 1)
                .replacen("HKCU\\", "HKEY_CURRENT_USER\\", 1);
            let out = dir.join(format!("{id}.png"));
            script.push_str(&format!(
                "$i=(Get-ItemProperty -LiteralPath 'Registry::{}').DisplayIcon\n\
                 if($i){{$p=($i -replace ',\\s*-?\\d+$','').Trim('\"')\n\
                 if(Test-Path -LiteralPath $p){{[System.Drawing.Icon]::ExtractAssociatedIcon($p).ToBitmap().Save('{}',[System.Drawing.Imaging.ImageFormat]::Png)}}}}\n",
                quote(&key),
                quote(&out.to_string_lossy()),
            ));
        }
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
}
