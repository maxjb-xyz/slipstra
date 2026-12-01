//! Look: light or dark mode and the wallpaper. Read through each OS's own settings, best effort.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub dark_mode: Option<bool>,
    pub wallpaper: Option<String>,
}

pub fn scan() -> Look {
    imp::scan()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub fn scan() -> Look {
        Look {
            // The key only exists in dark mode; a failed read means light mode.
            dark_mode: Some(
                run("defaults", &["read", "-g", "AppleInterfaceStyle"]).as_deref() == Some("Dark"),
            ),
            // Asking System Events for the picture would trigger an automation permission
            // prompt on first scan; the wallpaper store is read in Phase 3 instead.
            wallpaper: None,
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    pub fn scan() -> Look {
        let scheme = run(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "color-scheme"],
        );
        let uri = run(
            "gsettings",
            &["get", "org.gnome.desktop.background", "picture-uri"],
        );
        Look {
            dark_mode: scheme.map(|s| parse_gnome_scheme(&s)),
            wallpaper: uri.and_then(|u| parse_gnome_uri(&u)),
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    pub fn scan() -> Look {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let light: Option<u32> = hkcu
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_value("AppsUseLightTheme"))
            .ok();
        let wallpaper: Option<String> = hkcu
            .open_subkey(r"Control Panel\Desktop")
            .and_then(|k| k.get_value("WallPaper"))
            .ok()
            .filter(|w: &String| !w.is_empty());
        Look {
            dark_mode: light.map(|l| l == 0),
            wallpaper,
        }
    }
}

/// `'prefer-dark'` → true; `'default'` / `'prefer-light'` → false.
#[allow(dead_code)]
fn parse_gnome_scheme(s: &str) -> bool {
    s.trim_matches('\'') == "prefer-dark"
}

/// `'file:///home/a/Pictures/x.jpg'` → `/home/a/Pictures/x.jpg`.
#[allow(dead_code)]
fn parse_gnome_uri(s: &str) -> Option<String> {
    let s = s.trim_matches('\'');
    let path = s.strip_prefix("file://").unwrap_or(s);
    (!path.is_empty()).then(|| percent_decode(path))
}

#[allow(dead_code)]
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gnome_values() {
        assert!(parse_gnome_scheme("'prefer-dark'"));
        assert!(!parse_gnome_scheme("'default'"));
        assert_eq!(
            parse_gnome_uri("'file:///home/a/My%20Pictures/x.jpg'").as_deref(),
            Some("/home/a/My Pictures/x.jpg")
        );
        assert_eq!(parse_gnome_uri("''"), None);
    }
}
