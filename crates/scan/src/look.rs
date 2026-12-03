//! Look: light or dark mode, the wallpaper, the accent color and how long the screen waits
//! before it locks. Read through each OS's own settings, best effort.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub dark_mode: Option<bool>,
    /// The wallpaper picture's path, when it's a picture file (not a dynamic or built-in one).
    pub wallpaper: Option<String>,
    /// One of [`ACCENTS`] by name.
    pub accent: Option<String>,
    /// Minutes of no use before the screen saver or lock starts; 0 for never.
    pub idle_minutes: Option<u32>,
}

pub fn scan() -> Look {
    imp::scan()
}

/// Accent colors every OS can show, by name: (name, RGB, macOS `AppleAccentColor`,
/// GNOME `accent-color`). The Mac has no teal, so teal is blue there.
pub const ACCENTS: [(&str, [u8; 3], i32, &str); 9] = [
    ("blue", [0x00, 0x7a, 0xff], 4, "blue"),
    ("teal", [0x21, 0x90, 0xa4], 4, "teal"),
    ("green", [0x62, 0xba, 0x46], 3, "green"),
    ("yellow", [0xff, 0xc6, 0x00], 2, "yellow"),
    ("orange", [0xf7, 0x82, 0x1b], 1, "orange"),
    ("red", [0xe0, 0x38, 0x3e], 0, "red"),
    ("pink", [0xf7, 0x4f, 0x9e], 6, "pink"),
    ("purple", [0xa5, 0x50, 0xa7], 5, "purple"),
    ("graphite", [0x8c, 0x8c, 0x8c], -1, "slate"),
];

/// The accent closest to an RGB color by hue; grays are graphite.
pub fn nearest_accent(rgb: [u8; 3]) -> &'static str {
    let (h, sat) = hue(rgb);
    if sat < 0.2 {
        return "graphite";
    }
    ACCENTS
        .iter()
        .filter(|a| a.0 != "graphite")
        .min_by(|a, b| {
            let d = |c: [u8; 3]| {
                let d = (hue(c).0 - h).abs();
                d.min(360.0 - d)
            };
            d(a.1).total_cmp(&d(b.1))
        })
        .map(|a| a.0)
        .unwrap_or("blue")
}

/// Hue in degrees and HSV saturation.
fn hue([r, g, b]: [u8; 3]) -> (f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let sat = if max == 0.0 { 0.0 } else { d / max };
    if d == 0.0 {
        return (0.0, sat);
    }
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, sat)
}

pub fn accent(name: &str) -> Option<&'static (&'static str, [u8; 3], i32, &'static str)> {
    ACCENTS.iter().find(|(n, ..)| *n == name)
}

/// `"61,174,233"` (KDE's AccentColor) → RGB.
pub fn parse_rgb_triplet(s: &str) -> Option<[u8; 3]> {
    let v: Vec<u8> = s
        .trim()
        .split(',')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<_>>()?;
    v.try_into().ok()
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(cmd).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Only a picture that's still there can travel.
#[allow(dead_code)]
fn existing(path: String) -> Option<String> {
    std::path::Path::new(&path).is_file().then_some(path)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub fn scan() -> Look {
        let idle = run(
            "defaults",
            &["-currentHost", "read", "com.apple.screensaver", "idleTime"],
        )
        .and_then(|s| s.parse::<u32>().ok())
        .map(|secs| secs / 60);
        Look {
            // The key only exists in dark mode; a failed read means light mode.
            dark_mode: Some(
                run("defaults", &["read", "-g", "AppleInterfaceStyle"]).as_deref() == Some("Dark"),
            ),
            wallpaper: mac_wallpaper().and_then(existing),
            // No key means Multicolor, which other OSes don't have.
            accent: run("defaults", &["read", "-g", "AppleAccentColor"])
                .and_then(|s| s.parse::<i32>().ok())
                .and_then(|i| ACCENTS.iter().find(|a| a.2 == i))
                .map(|a| a.0.to_string()),
            idle_minutes: idle,
        }
    }

    /// The picture in the wallpaper store (macOS 14 and later), read without asking System
    /// Events, which would prompt for automation permission.
    fn mac_wallpaper() -> Option<String> {
        let home = crate::home()?;
        let index = home.join("Library/Application Support/com.apple.wallpaper/Store/Index.plist");
        let index = index.to_str()?;
        ["AllSpacesAndDisplays", "SystemDefault"]
            .iter()
            .find_map(|top| {
                let key = format!("{top}.Desktop.Content.Choices.0.Files.0.relative");
                run("plutil", &["-extract", &key, "raw", "-o", "-", index])
            })
            .and_then(|url| super::parse_file_url(&url))
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    pub fn scan() -> Look {
        let kde = run("which", &["plasma-apply-colorscheme"]).is_some();
        let kread = |file: &str, group: &str, key: &str| {
            run(
                "kreadconfig6",
                &["--file", file, "--group", group, "--key", key],
            )
            .or_else(|| {
                run(
                    "kreadconfig5",
                    &["--file", file, "--group", group, "--key", key],
                )
            })
            .filter(|s| !s.is_empty())
        };
        let scheme = run(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "color-scheme"],
        );
        if kde {
            let autolock = kread("kscreenlockerrc", "Daemon", "Autolock");
            let timeout = kread("kscreenlockerrc", "Daemon", "Timeout")
                .and_then(|s| s.parse().ok())
                .unwrap_or(5);
            return Look {
                dark_mode: kread("kdeglobals", "General", "ColorScheme")
                    .map(|s| s.to_lowercase().contains("dark"))
                    .or(scheme.map(|s| parse_gnome_scheme(&s))),
                wallpaper: crate::home()
                    .and_then(|h| {
                        std::fs::read_to_string(
                            h.join(".config/plasma-org.kde.plasma.desktop-appletsrc"),
                        )
                        .ok()
                    })
                    .and_then(|t| parse_plasma_wallpaper(&t))
                    .and_then(existing),
                accent: kread("kdeglobals", "General", "AccentColor")
                    .and_then(|s| parse_rgb_triplet(&s))
                    .map(|rgb| nearest_accent(rgb).to_string()),
                idle_minutes: Some(if autolock.as_deref() == Some("false") {
                    0
                } else {
                    timeout
                }),
            };
        }
        let uri = run(
            "gsettings",
            &["get", "org.gnome.desktop.background", "picture-uri"],
        );
        let accent = run(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "accent-color"],
        );
        let idle = run(
            "gsettings",
            &["get", "org.gnome.desktop.session", "idle-delay"],
        );
        Look {
            dark_mode: scheme.map(|s| parse_gnome_scheme(&s)),
            wallpaper: uri
                .and_then(|u| parse_file_url(u.trim_matches('\'')))
                .and_then(existing),
            accent: accent.and_then(|a| {
                let a = a.trim_matches('\'');
                ACCENTS.iter().find(|x| x.3 == a).map(|x| x.0.to_string())
            }),
            idle_minutes: idle.and_then(|s| parse_gnome_uint(&s)).map(|s| s / 60),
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
        // Windows keeps its own copy when the original is gone.
        let wallpaper = wallpaper.and_then(existing).or_else(|| {
            let appdata = std::env::var("APPDATA").ok()?;
            existing(format!(
                r"{appdata}\Microsoft\Windows\Themes\TranscodedWallpaper"
            ))
        });
        // ABGR.
        let accent: Option<u32> = hkcu
            .open_subkey(r"Software\Microsoft\Windows\DWM")
            .and_then(|k| k.get_value("AccentColor"))
            .ok();
        Look {
            dark_mode: light.map(|l| l == 0),
            wallpaper,
            accent: accent
                .map(|c| nearest_accent([c as u8, (c >> 8) as u8, (c >> 16) as u8]).to_string()),
            idle_minutes: powercfg_idle_secs().map(|s| s / 60),
        }
    }

    /// The current power plan's "turn off the display after", on AC power, in seconds.
    fn powercfg_idle_secs() -> Option<u32> {
        let out = std::process::Command::new("powercfg")
            .args(["/query", "SCHEME_CURRENT", "SUB_VIDEO", "VIDEOIDLE"])
            .output()
            .ok()?;
        super::parse_powercfg_ac(&String::from_utf8_lossy(&out.stdout))
    }
}

/// `Current AC Power Setting Index: 0x0000012c` → 300.
pub fn parse_powercfg_ac(out: &str) -> Option<u32> {
    let line = out
        .lines()
        .find(|l| l.contains("Current AC Power Setting Index"))?;
    let hex = line.rsplit(':').next()?.trim().strip_prefix("0x")?;
    u32::from_str_radix(hex, 16).ok()
}

/// `uint32 300` → 300.
pub fn parse_gnome_uint(s: &str) -> Option<u32> {
    s.split_whitespace().last()?.parse().ok()
}

/// `'prefer-dark'` → true; `'default'` / `'prefer-light'` → false.
#[allow(dead_code)]
fn parse_gnome_scheme(s: &str) -> bool {
    s.trim_matches('\'') == "prefer-dark"
}

/// `file:///home/a/My%20Pictures/x.jpg` → `/home/a/My Pictures/x.jpg`. A bare path is kept.
pub fn parse_file_url(s: &str) -> Option<String> {
    let s = s.trim();
    let path = s.strip_prefix("file://").unwrap_or(s);
    (!path.is_empty()).then(|| percent_decode(path))
}

/// The picture of the first desktop in Plasma's `plasma-org.kde.plasma.desktop-appletsrc`:
/// `Image=file:///...` under a `[...][Wallpaper][org.kde.image][General]` group.
pub fn parse_plasma_wallpaper(text: &str) -> Option<String> {
    let mut in_image = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_image = line.ends_with("[Wallpaper][org.kde.image][General]");
            continue;
        }
        if in_image {
            if let Some(v) = line.strip_prefix("Image=") {
                if let Some(p) = parse_file_url(v) {
                    return Some(p);
                }
            }
        }
    }
    None
}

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

/// A name for a wallpaper file that keeps its kind: the file's own name, with an extension
/// from its first bytes when it has none (Windows' `TranscodedWallpaper`).
pub fn wallpaper_file_name(path: &str, head: &[u8]) -> String {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or("wallpaper")
        .replace(':', "_");
    if name.rfind('.').is_some_and(|i| i > 0) {
        return name;
    }
    let ext = if head.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpg"
    } else if head.starts_with(b"\x89PNG") {
        "png"
    } else if head.len() >= 12 && &head[4..12] == b"ftypheic" {
        "heic"
    } else if head.starts_with(b"RIFF") {
        "webp"
    } else if head.starts_with(b"BM") {
        "bmp"
    } else {
        "jpg"
    };
    format!("{name}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gnome_values() {
        assert!(parse_gnome_scheme("'prefer-dark'"));
        assert!(!parse_gnome_scheme("'default'"));
        assert_eq!(
            parse_file_url("file:///home/a/My%20Pictures/x.jpg").as_deref(),
            Some("/home/a/My Pictures/x.jpg")
        );
        assert_eq!(parse_file_url(""), None);
        assert_eq!(parse_gnome_uint("uint32 300"), Some(300));
    }

    #[test]
    fn reads_plasmas_wallpaper() {
        let text = "[Containments][1]\nplugin=org.kde.plasma.folder\n\n\
                    [Containments][1][Wallpaper][org.kde.image][General]\n\
                    Image=file:///home/max/Pictures/Lake%20View.jpg\nSlidePaths=/x\n";
        assert_eq!(
            parse_plasma_wallpaper(text).as_deref(),
            Some("/home/max/Pictures/Lake View.jpg")
        );
        assert_eq!(parse_plasma_wallpaper("[General]\nImage=x\n"), None);
    }

    #[test]
    fn matches_accents_across_oses() {
        assert_eq!(nearest_accent([0x3d, 0xae, 0xe9]), "blue"); // KDE's Breeze blue
        assert_eq!(nearest_accent([0xe9, 0x3a, 0x3a]), "red");
        assert_eq!(nearest_accent([0x80, 0x80, 0x84]), "graphite");
        for (name, rgb, ..) in ACCENTS {
            assert_eq!(nearest_accent(rgb), name);
        }
        assert_eq!(parse_rgb_triplet("61,174,233"), Some([61, 174, 233]));
        assert_eq!(parse_rgb_triplet("61,174"), None);
        assert_eq!(accent("graphite").map(|a| a.3), Some("slate"));
    }

    #[test]
    fn reads_windows_values() {
        let out = "    Current AC Power Setting Index: 0x0000012c\r\n    Current DC Power Setting Index: 0x000000b4\r\n";
        assert_eq!(parse_powercfg_ac(out), Some(300));
        assert_eq!(
            wallpaper_file_name(
                r"C:\Users\m\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper",
                &[0xff, 0xd8, 0xff, 0xe0]
            ),
            "TranscodedWallpaper.jpg"
        );
        assert_eq!(
            wallpaper_file_name("/home/m/Pictures/a b.png", b""),
            "a b.png"
        );
    }
}
