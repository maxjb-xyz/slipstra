//! The rest of the look, across operating systems:
//!
//! - `look:wallpaper`, value `{ "file": "Lake.jpg", "chunks": [...], "bytes": n }`: the
//!   picture travels as file chunks and is saved in `~/Pictures/Slipstra`, then set as the
//!   desktop picture (KDE Plasma, GNOME, macOS through AppKit, Windows through
//!   `SystemParametersInfo`).
//! - `look:accent-color`, value `{ "accent": "blue" }`, one of
//!   [`slipstra_scan::look::ACCENTS`]: macOS, KDE Plasma and GNOME 47 or later. Windows
//!   keeps its accent in several derived registry values that only its Settings app writes
//!   consistently, so it isn't set there yet.
//! - `look:idle-lock`, value `{ "minutes": 5 }` (0 for never): the screen saver on macOS,
//!   the screen lock on KDE Plasma and GNOME, the display timeout on Windows.
//! - A Mac wallpaper also carries `mac`, its exact choice from the wallpaper store
//!   ([`slipstra_scan::mac_wallpaper`]): another Mac shows the same moving (aerial) or
//!   Dynamic Desktop wallpaper, and other OSes get the still picture. A moving wallpaper
//!   with no still picture is scoped to macOS.
//! - `look:screensaver`, scoped to one OS: the Mac's screen saver choice (or its module on
//!   macOS 13 and earlier), or a Windows `.scr` from System32 with its timeout. Linux
//!   desktops have no screen savers to carry.
//!
//! Removing an item leaves the look as it is; undo puts back what was there before.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};
use slipstra_scan::look::{accent, parse_file_url, parse_plasma_wallpaper, parse_powercfg_ac};
use slipstra_scan::mac_wallpaper::MacChoice;

use super::file::{write_atomic, FileApplier};
use super::look::{kde_read, kde_write, linux_desktop, Desktop};
use super::str_field;
use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const WALLPAPER_ID: &str = "look:wallpaper";
pub const ACCENT_ID: &str = "look:accent-color";
pub const IDLE_ID: &str = "look:idle-lock";
pub const SCREENSAVER_ID: &str = "look:screensaver";

const GNOME_BG: &str = "org.gnome.desktop.background";
const GNOME_UI: &str = "org.gnome.desktop.interface";
const PLASMA_APPLETS: &str = ".config/plasma-org.kde.plasma.desktop-appletsrc";
const MAC_WALLPAPER_INDEX: &str =
    "Library/Application Support/com.apple.wallpaper/Store/Index.plist";

fn unknown_desktop(what: &str) -> String {
    format!("Slipstra doesn't know this desktop's {what} yet (it knows KDE Plasma and GNOME)")
}

/// `file:///...` for GNOME, with the characters a URI can't hold escaped.
fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A string as a literal for a PowerShell single-quoted string.
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

// ---------------------------------------------------------------------------------------

pub struct Wallpaper {
    os: Os,
    shell: Arc<dyn Shell>,
    files: FileApplier,
}

impl Wallpaper {
    pub fn new(os: Os, shell: Arc<dyn Shell>, files: FileApplier) -> Self {
        Self { os, shell, files }
    }

    fn file(item: &Item) -> Result<&str> {
        str_field(item, "file")
            .filter(|f| {
                !f.is_empty()
                    && !f.starts_with('.')
                    && !f.contains(['/', '\\', ':'])
                    && f.len() <= 200
            })
            .ok_or_else(|| failed("the wallpaper has no usable file name"))
    }

    fn target(&self, item: &Item) -> Result<PathBuf> {
        let rel = format!("Pictures/Slipstra/{}", Self::file(item)?);
        self.files.resolve(&rel).map_err(failed)
    }

    /// The exact Mac choice, on a Mac that has every file it needs (a Dynamic Desktop
    /// from a newer macOS may not be here; aerials are downloaded by macOS itself).
    fn mac_choice(&self, item: &Item) -> Option<MacChoice> {
        if self.os != Os::Macos {
            return None;
        }
        let choice: MacChoice = serde_json::from_value(item.value.get("mac")?.clone()).ok()?;
        choice
            .files
            .iter()
            .all(|f| Path::new(f).is_file())
            .then_some(choice)
    }

    /// Where the current wallpaper picture is, if it's a picture file.
    fn current(&self) -> Option<String> {
        match self.os {
            Os::Linux => match linux_desktop(self.shell.as_ref())? {
                Desktop::Kde => {
                    let path = self.files.resolve(PLASMA_APPLETS).ok()?;
                    parse_plasma_wallpaper(&std::fs::read_to_string(path).ok()?)
                }
                Desktop::Gnome => {
                    let uri = self
                        .shell
                        .run_ok("gsettings", &["get", GNOME_BG, "picture-uri"])
                        .ok()?;
                    parse_file_url(uri.trim().trim_matches('\''))
                }
            },
            Os::Macos => {
                let index = self.files.resolve(MAC_WALLPAPER_INDEX).ok()?;
                let index = index.to_string_lossy();
                ["AllSpacesAndDisplays", "SystemDefault"]
                    .iter()
                    .find_map(|top| {
                        let key = format!("{top}.Desktop.Content.Choices.0.Files.0.relative");
                        self.shell
                            .run_ok("plutil", &["-extract", &key, "raw", "-o", "-", &index])
                            .ok()
                    })
                    .and_then(|u| parse_file_url(u.trim()))
            }
            Os::Windows => {
                let out = self
                    .shell
                    .run_ok(
                        "reg",
                        &["query", r"HKCU\Control Panel\Desktop", "/v", "WallPaper"],
                    )
                    .ok()?;
                parse_reg_sz(&out)
            }
        }
    }

    fn set(&self, path: &Path) -> Result<()> {
        let shown = path.to_string_lossy().into_owned();
        match self.os {
            Os::Linux => match linux_desktop(self.shell.as_ref()) {
                Some(Desktop::Kde) => self
                    .shell
                    .run_ok("plasma-apply-wallpaperimage", &[&shown])
                    .map(drop),
                Some(Desktop::Gnome) => {
                    let uri = file_uri(path);
                    self.shell
                        .run_ok("gsettings", &["set", GNOME_BG, "picture-uri", &uri])?;
                    // Newer GNOME keeps a second picture for dark mode.
                    let _ = self
                        .shell
                        .run("gsettings", &["set", GNOME_BG, "picture-uri-dark", &uri]);
                    Ok(())
                }
                None => Err(failed(unknown_desktop("wallpaper"))),
            },
            Os::Macos => {
                // AppKit through JavaScript for Automation: no System Events permission prompt.
                let literal = serde_json::to_string(&shown).unwrap_or_default();
                let script = format!(
                    "ObjC.import('AppKit');\
                     const url = $.NSURL.fileURLWithPath({literal});\
                     const ws = $.NSWorkspace.sharedWorkspace;\
                     const screens = $.NSScreen.screens;\
                     for (let i = 0; i < screens.count; i++) {{\
                       if (!ws.setDesktopImageURLForScreenOptionsError(url, screens.objectAtIndex(i), $({{}}), null)) throw new Error('refused');\
                     }}"
                );
                self.shell
                    .run_ok("osascript", &["-l", "JavaScript", "-e", &script])
                    .map(drop)
            }
            Os::Windows => {
                let script = format!(
                    "Add-Type -TypeDefinition 'using System.Runtime.InteropServices; public class SlipstraWallpaper {{ [DllImport(\"user32.dll\", CharSet = CharSet.Unicode, SetLastError = true)] public static extern bool SystemParametersInfo(int action, int param, string value, int flags); }}'; \
                     if (-not [SlipstraWallpaper]::SystemParametersInfo(20, 0, {}, 3)) {{ exit 1 }}",
                    ps_quote(&shown)
                );
                self.shell
                    .run_ok(
                        "powershell",
                        &["-NoProfile", "-NonInteractive", "-Command", &script],
                    )
                    .map(drop)
            }
        }
    }
}

/// `    WallPaper    REG_SZ    C:\Users\m\Pictures\a.jpg` → the path.
pub fn parse_reg_sz(out: &str) -> Option<String> {
    let line = out.lines().find(|l| l.contains("REG_SZ"))?;
    let (_, value) = line.split_once("REG_SZ")?;
    Some(value.trim().to_string()).filter(|v| !v.is_empty())
}

impl Applier for Wallpaper {
    fn name(&self) -> &'static str {
        "wallpaper"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Look && item.id == WALLPAPER_ID
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let file = str_field(item, "file").unwrap_or("the picture");
        match action {
            Action::Remove => "stop syncing the wallpaper (left as it is)".into(),
            _ => format!("set the wallpaper to {file}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove || self.mac_choice(item).is_some() {
            return Ok(());
        }
        if item.value.get("file").is_none() && item.value.get("mac").is_some() {
            return Err("this Mac doesn't have that wallpaper (it may need a newer macOS)".into());
        }
        self.target(item).map_err(|e| e.to_string())?;
        if self.os == Os::Linux && linux_desktop(self.shell.as_ref()).is_none() {
            return Err(unknown_desktop("wallpaper"));
        }
        self.files.content(item).map(drop)
    }

    fn capture(&self, _item: &Item) -> Result<Value> {
        let mut before = json!({ "path": self.current() });
        if self.os == Os::Macos {
            before["macStore"] = mac_store_snapshot(&self.files);
        }
        Ok(before)
    }

    fn apply(&self, item: &Item) -> Result<()> {
        if let Some(choice) = self.mac_choice(item) {
            return set_mac_choice(&self.files, self.shell.as_ref(), "Desktop", &choice);
        }
        let bytes = self.files.content(item).map_err(failed)?;
        let path = self.target(item)?;
        write_atomic(&path, &bytes)?;
        self.set(&path)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, _item: &Item, before: &Value) -> Result<()> {
        if let Some(store) = before.get("macStore").filter(|v| !v.is_null()) {
            return restore_mac_store(&self.files, self.shell.as_ref(), store);
        }
        match before.get("path").and_then(Value::as_str) {
            Some(p) if Path::new(p).is_file() => self.set(Path::new(p)),
            _ => Ok(()),
        }
    }
}

// ---------------------------------------------------------------------------------------

pub struct AccentColor {
    os: Os,
    shell: Arc<dyn Shell>,
}

impl AccentColor {
    pub fn new(os: Os, shell: Arc<dyn Shell>) -> Self {
        Self { os, shell }
    }

    fn wanted(
        item: &Item,
    ) -> std::result::Result<&'static (&'static str, [u8; 3], i32, &'static str), String> {
        let name = str_field(item, "accent").unwrap_or("");
        accent(name).ok_or_else(|| format!("Slipstra doesn't know the accent color {name:?}"))
    }

    fn hex([r, g, b]: [u8; 3]) -> String {
        format!("#{r:02x}{g:02x}{b:02x}")
    }

    fn gnome_has_accents(&self) -> bool {
        self.shell
            .run("gsettings", &["get", GNOME_UI, "accent-color"])
            .is_ok_and(|o| o.success)
    }

    fn set_kde(&self, rgb: [u8; 3]) -> Result<()> {
        self.shell
            .run_ok(
                "plasma-apply-colorscheme",
                &["--accent-color", &Self::hex(rgb)],
            )
            .map(drop)
    }

    fn set_mac(&self, value: Option<i64>) -> Result<()> {
        match value {
            Some(v) => self
                .shell
                .run_ok(
                    "defaults",
                    &["write", "-g", "AppleAccentColor", "-int", &v.to_string()],
                )
                .map(drop),
            // No value is Multicolor.
            None => {
                let _ = self
                    .shell
                    .run("defaults", &["delete", "-g", "AppleAccentColor"]);
                Ok(())
            }
        }
    }
}

impl Applier for AccentColor {
    fn name(&self) -> &'static str {
        "accent"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Look && item.id == ACCENT_ID
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        match (action, Self::wanted(item)) {
            (Action::Remove, _) => "stop syncing the accent color (left as it is)".into(),
            (_, Ok(a)) => format!("set the accent color to {}", a.0),
            (_, Err(_)) => "set the accent color".into(),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        Self::wanted(item)?;
        match self.os {
            Os::Windows => Err("Slipstra can't set the accent color on Windows yet".into()),
            Os::Linux => match linux_desktop(self.shell.as_ref()) {
                Some(Desktop::Kde) => Ok(()),
                Some(Desktop::Gnome) if self.gnome_has_accents() => Ok(()),
                Some(Desktop::Gnome) => Err("accent colors need GNOME 47 or later".into()),
                None => Err(unknown_desktop("accent color")),
            },
            Os::Macos => Ok(()),
        }
    }

    fn capture(&self, _item: &Item) -> Result<Value> {
        Ok(match self.os {
            Os::Linux if linux_desktop(self.shell.as_ref()) == Some(Desktop::Kde) => {
                json!({ "kdeAccent": kde_read(self.shell.as_ref(), "kdeglobals", "General", "AccentColor") })
            }
            Os::Linux => {
                let raw = self
                    .shell
                    .run_ok("gsettings", &["get", GNOME_UI, "accent-color"])?;
                json!({ "gnomeAccent": raw.trim().trim_matches('\'') })
            }
            Os::Macos => json!({
                "macAccent": self
                    .shell
                    .run_ok("defaults", &["read", "-g", "AppleAccentColor"])
                    .ok()
                    .and_then(|s| s.trim().parse::<i64>().ok())
            }),
            Os::Windows => json!({}),
        })
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let (_, rgb, mac, gnome) = *Self::wanted(item).map_err(failed)?;
        match self.os {
            Os::Linux => match linux_desktop(self.shell.as_ref()) {
                Some(Desktop::Kde) => self.set_kde(rgb),
                _ => self
                    .shell
                    .run_ok("gsettings", &["set", GNOME_UI, "accent-color", gnome])
                    .map(drop),
            },
            Os::Macos => self.set_mac(Some(mac as i64)),
            Os::Windows => Err(failed("Slipstra can't set the accent color on Windows yet")),
        }
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, _item: &Item, before: &Value) -> Result<()> {
        if let Some(v) = before.get("kdeAccent") {
            return match v.as_str().and_then(slipstra_scan::look::parse_rgb_triplet) {
                Some(rgb) => self.set_kde(rgb),
                // The color scheme's own accent: drop the override.
                None => kde_write(
                    self.shell.as_ref(),
                    "kdeglobals",
                    "General",
                    "AccentColor",
                    None,
                ),
            };
        }
        if let Some(name) = before.get("gnomeAccent").and_then(Value::as_str) {
            return self
                .shell
                .run_ok("gsettings", &["set", GNOME_UI, "accent-color", name])
                .map(drop);
        }
        if let Some(v) = before.get("macAccent") {
            return self.set_mac(v.as_i64());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------

pub struct IdleLock {
    os: Os,
    shell: Arc<dyn Shell>,
}

const KDE_LOCKER: &str = "kscreenlockerrc";

impl IdleLock {
    pub fn new(os: Os, shell: Arc<dyn Shell>) -> Self {
        Self { os, shell }
    }

    fn wanted(item: &Item) -> std::result::Result<u32, String> {
        item.value
            .get("minutes")
            .and_then(Value::as_u64)
            .filter(|m| *m <= 24 * 60)
            .map(|m| m as u32)
            .ok_or_else(|| format!("{} needs a number of minutes", item.id))
    }

    fn set_kde(&self, minutes: u32) -> Result<()> {
        let sh = self.shell.as_ref();
        if minutes == 0 {
            kde_write(sh, KDE_LOCKER, "Daemon", "Autolock", Some("false"))?;
        } else {
            kde_write(sh, KDE_LOCKER, "Daemon", "Autolock", Some("true"))?;
            kde_write(
                sh,
                KDE_LOCKER,
                "Daemon",
                "Timeout",
                Some(&minutes.to_string()),
            )?;
        }
        // Tell the screen locker to read its settings again.
        let _ = self.shell.run(
            "dbus-send",
            &[
                "--session",
                "--type=method_call",
                "--dest=org.freedesktop.ScreenSaver",
                "/ScreenSaver",
                "org.kde.screensaver.configure",
            ],
        );
        Ok(())
    }

    fn set_gnome(&self, secs: u32) -> Result<()> {
        self.shell
            .run_ok(
                "gsettings",
                &[
                    "set",
                    "org.gnome.desktop.session",
                    "idle-delay",
                    &secs.to_string(),
                ],
            )
            .map(drop)
    }

    fn set_mac(&self, secs: u32) -> Result<()> {
        self.shell
            .run_ok(
                "defaults",
                &[
                    "-currentHost",
                    "write",
                    "com.apple.screensaver",
                    "idleTime",
                    "-int",
                    &secs.to_string(),
                ],
            )
            .map(drop)
    }

    fn set_windows(&self, ac: u32, dc: u32) -> Result<()> {
        for (which, secs) in [("/setacvalueindex", ac), ("/setdcvalueindex", dc)] {
            self.shell.run_ok(
                "powercfg",
                &[
                    which,
                    "SCHEME_CURRENT",
                    "SUB_VIDEO",
                    "VIDEOIDLE",
                    &secs.to_string(),
                ],
            )?;
        }
        self.shell
            .run_ok("powercfg", &["/setactive", "SCHEME_CURRENT"])
            .map(drop)
    }
}

/// `Current DC Power Setting Index: 0x000000b4` → 180.
pub fn parse_powercfg_dc(out: &str) -> Option<u32> {
    let line = out
        .lines()
        .find(|l| l.contains("Current DC Power Setting Index"))?;
    let hex = line.rsplit(':').next()?.trim().strip_prefix("0x")?;
    u32::from_str_radix(hex, 16).ok()
}

impl Applier for IdleLock {
    fn name(&self) -> &'static str {
        "idle-lock"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Look && item.id == IDLE_ID
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        match (action, Self::wanted(item)) {
            (Action::Remove, _) => "stop syncing when the screen locks (left as it is)".into(),
            (_, Ok(0)) => "never lock the screen when idle".into(),
            (_, Ok(m)) => format!("lock the screen after {m} min idle"),
            (_, Err(_)) => "set when the screen locks".into(),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        Self::wanted(item)?;
        if self.os == Os::Linux && linux_desktop(self.shell.as_ref()).is_none() {
            return Err(unknown_desktop("screen lock"));
        }
        Ok(())
    }

    fn capture(&self, _item: &Item) -> Result<Value> {
        let sh = self.shell.as_ref();
        Ok(match self.os {
            Os::Linux if linux_desktop(sh) == Some(Desktop::Kde) => json!({
                "kdeAutolock": kde_read(sh, KDE_LOCKER, "Daemon", "Autolock"),
                "kdeTimeout": kde_read(sh, KDE_LOCKER, "Daemon", "Timeout"),
            }),
            Os::Linux => {
                let raw = self.shell.run_ok(
                    "gsettings",
                    &["get", "org.gnome.desktop.session", "idle-delay"],
                )?;
                json!({ "gnomeIdleSecs": slipstra_scan::look::parse_gnome_uint(&raw) })
            }
            Os::Macos => json!({
                "macIdleSecs": self
                    .shell
                    .run_ok("defaults", &["-currentHost", "read", "com.apple.screensaver", "idleTime"])
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
            }),
            Os::Windows => {
                let out = self.shell.run_ok(
                    "powercfg",
                    &["/query", "SCHEME_CURRENT", "SUB_VIDEO", "VIDEOIDLE"],
                )?;
                json!({ "acSecs": parse_powercfg_ac(&out), "dcSecs": parse_powercfg_dc(&out) })
            }
        })
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let minutes = Self::wanted(item).map_err(failed)?;
        match self.os {
            Os::Linux => match linux_desktop(self.shell.as_ref()) {
                Some(Desktop::Kde) => self.set_kde(minutes),
                _ => self.set_gnome(minutes * 60),
            },
            Os::Macos => self.set_mac(minutes * 60),
            Os::Windows => self.set_windows(minutes * 60, minutes * 60),
        }
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, _item: &Item, before: &Value) -> Result<()> {
        let num = |k: &str| before.get(k).and_then(Value::as_u64).map(|v| v as u32);
        if before.get("kdeAutolock").is_some() || before.get("kdeTimeout").is_some() {
            let sh = self.shell.as_ref();
            let s = |k: &str| before.get(k).and_then(Value::as_str);
            kde_write(sh, KDE_LOCKER, "Daemon", "Autolock", s("kdeAutolock"))?;
            kde_write(sh, KDE_LOCKER, "Daemon", "Timeout", s("kdeTimeout"))?;
            return Ok(());
        }
        if let Some(secs) = num("gnomeIdleSecs") {
            return self.set_gnome(secs);
        }
        if before.get("macIdleSecs").is_some() {
            return match num("macIdleSecs") {
                Some(secs) => self.set_mac(secs),
                None => {
                    let _ = self.shell.run(
                        "defaults",
                        &[
                            "-currentHost",
                            "delete",
                            "com.apple.screensaver",
                            "idleTime",
                        ],
                    );
                    Ok(())
                }
            };
        }
        if let (Some(ac), Some(dc)) = (num("acSecs"), num("dcSecs")) {
            return self.set_windows(ac, dc);
        }
        Ok(())
    }
}

// ---- The Mac wallpaper store ------------------------------------------------------------

/// The wallpaper store as it is, base64, for undo; null when there's none.
fn mac_store_snapshot(files: &FileApplier) -> Value {
    use base64::Engine as _;
    files
        .resolve(MAC_WALLPAPER_INDEX)
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .map(|b| Value::String(base64::engine::general_purpose::STANDARD.encode(b)))
        .unwrap_or(Value::Null)
}

/// Write `choice` for `part` (`Desktop` or `Idle`) into the store and have macOS reload it.
fn set_mac_choice(
    files: &FileApplier,
    shell: &dyn Shell,
    part: &str,
    choice: &MacChoice,
) -> Result<()> {
    let path = files.resolve(MAC_WALLPAPER_INDEX).map_err(failed)?;
    let before = std::fs::read(&path).ok();
    let after = slipstra_scan::mac_wallpaper::set_choice(before.as_deref(), part, choice)
        .map_err(failed)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_atomic(&path, &after)?;
    reload_wallpaper(shell);
    Ok(())
}

fn restore_mac_store(files: &FileApplier, shell: &dyn Shell, store: &Value) -> Result<()> {
    use base64::Engine as _;
    let Some(b64) = store.as_str() else {
        return Ok(());
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| failed(format!("bad wallpaper snapshot: {e}")))?;
    let path = files.resolve(MAC_WALLPAPER_INDEX).map_err(failed)?;
    write_atomic(&path, &bytes)?;
    reload_wallpaper(shell);
    Ok(())
}

/// The wallpaper agent reads the store when it starts; macOS starts it again at once.
fn reload_wallpaper(shell: &dyn Shell) {
    let _ = shell.run("killall", &["WallpaperAgent"]);
}

// ---------------------------------------------------------------------------------------

/// The screen saver, on computers with the same OS as the one it came from.
pub struct ScreenSaver {
    os: Os,
    shell: Arc<dyn Shell>,
    files: FileApplier,
    /// Where Windows keeps its screen savers.
    system32: PathBuf,
}

const WIN_DESKTOP: &str = r"HKCU\Control Panel\Desktop";

impl ScreenSaver {
    pub fn new(os: Os, shell: Arc<dyn Shell>, files: FileApplier) -> Self {
        let windir = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        Self {
            os,
            shell,
            files,
            system32: windir.join("System32"),
        }
    }

    pub fn with_system32(mut self, dir: PathBuf) -> Self {
        self.system32 = dir;
        self
    }

    fn saver(item: &Item) -> std::result::Result<slipstra_scan::look::ScreenSaver, String> {
        serde_json::from_value(Value::Object(item.value.clone()))
            .map_err(|e| format!("the screen saver isn't readable: {e}"))
    }

    fn windows_file(&self, file: &str) -> std::result::Result<PathBuf, String> {
        let ok = file.to_ascii_lowercase().ends_with(".scr") && !file.contains(['/', '\\', ':']);
        if !ok {
            return Err(format!("{file} isn't a screen saver"));
        }
        let path = self.system32.join(file);
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "this computer doesn't have the {file} screen saver"
            ))
        }
    }

    fn reg_set(&self, name: &str, value: &str) -> Result<()> {
        self.shell
            .run_ok(
                "reg",
                &[
                    "add",
                    WIN_DESKTOP,
                    "/v",
                    name,
                    "/t",
                    "REG_SZ",
                    "/d",
                    value,
                    "/f",
                ],
            )
            .map(drop)
    }

    fn reg_get(&self, name: &str) -> Option<String> {
        let out = self
            .shell
            .run_ok("reg", &["query", WIN_DESKTOP, "/v", name])
            .ok()?;
        parse_reg_sz(&out)
    }

    fn set_windows(&self, file_path: &str, active: bool, secure: bool, timeout: u32) -> Result<()> {
        self.reg_set("SCRNSAVE.EXE", file_path)?;
        self.reg_set("ScreenSaveActive", if active { "1" } else { "0" })?;
        self.reg_set("ScreenSaverIsSecure", if secure { "1" } else { "0" })?;
        self.reg_set("ScreenSaveTimeOut", &timeout.to_string())?;
        let _ = self.shell.run(
            "rundll32.exe",
            &["user32.dll,UpdatePerUserSystemParameters"],
        );
        Ok(())
    }
}

impl Applier for ScreenSaver {
    fn name(&self) -> &'static str {
        "screen saver"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Look && item.id == SCREENSAVER_ID
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = str_field(item, "name").unwrap_or("the screen saver");
        match action {
            Action::Remove => "stop syncing the screen saver (left as it is)".into(),
            _ => format!("set the screen saver to {name}"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        let saver = Self::saver(item)?;
        match self.os {
            Os::Macos if saver.mac.is_some() => Ok(()),
            Os::Macos => match &saver.mac_module {
                Some(m) if Path::new(&m.path).exists() => Ok(()),
                Some(m) => Err(format!("this Mac doesn't have the {} screen saver", m.name)),
                None => Err("this screen saver is from another kind of computer".into()),
            },
            Os::Windows => match &saver.windows {
                Some(w) => self.windows_file(&w.file).map(drop),
                None => Err("this screen saver is from another kind of computer".into()),
            },
            Os::Linux => Err("Linux desktops have no screen savers to set".into()),
        }
    }

    fn capture(&self, _item: &Item) -> Result<Value> {
        Ok(match self.os {
            Os::Macos => json!({
                "macStore": mac_store_snapshot(&self.files),
                "moduleDict": self.shell
                    .run_ok("defaults", &["-currentHost", "export", "com.apple.screensaver", "-"])
                    .ok(),
            }),
            Os::Windows => json!({
                "file": self.reg_get("SCRNSAVE.EXE"),
                "active": self.reg_get("ScreenSaveActive"),
                "secure": self.reg_get("ScreenSaverIsSecure"),
                "timeout": self.reg_get("ScreenSaveTimeOut"),
            }),
            Os::Linux => Value::Null,
        })
    }

    fn apply(&self, item: &Item) -> Result<()> {
        self.check(&Action::Add, item).map_err(failed)?;
        let saver = Self::saver(item).map_err(failed)?;
        match (self.os, &saver.mac, &saver.mac_module, &saver.windows) {
            (Os::Macos, Some(choice), _, _) => {
                set_mac_choice(&self.files, self.shell.as_ref(), "Idle", choice)
            }
            (Os::Macos, None, Some(m), _) => self
                .shell
                .run_ok(
                    "defaults",
                    &[
                        "-currentHost",
                        "write",
                        "com.apple.screensaver",
                        "moduleDict",
                        "-dict",
                        "moduleName",
                        &m.name,
                        "path",
                        &m.path,
                        "type",
                        "0",
                    ],
                )
                .map(drop),
            (Os::Windows, _, _, Some(w)) => {
                let path = self.windows_file(&w.file).map_err(failed)?;
                self.set_windows(&path.to_string_lossy(), w.active, w.secure, w.timeout_secs)
            }
            _ => Err(failed("this screen saver can't be set here")),
        }
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, _item: &Item, before: &Value) -> Result<()> {
        match self.os {
            Os::Macos => {
                if let Some(store) = before.get("macStore").filter(|v| !v.is_null()) {
                    restore_mac_store(&self.files, self.shell.as_ref(), store)?;
                }
                if let Some(plist) = before.get("moduleDict").and_then(Value::as_str) {
                    let tmp = std::env::temp_dir().join("slipstra-screensaver.plist");
                    std::fs::write(&tmp, plist)?;
                    let _ = self.shell.run(
                        "defaults",
                        &[
                            "-currentHost",
                            "import",
                            "com.apple.screensaver",
                            &tmp.to_string_lossy(),
                        ],
                    );
                    let _ = std::fs::remove_file(tmp);
                }
                Ok(())
            }
            Os::Windows => {
                let get = |k: &str| before.get(k).and_then(Value::as_str);
                match get("file") {
                    Some(file) => self.set_windows(
                        file,
                        get("active") == Some("1"),
                        get("secure") == Some("1"),
                        get("timeout").and_then(|t| t.parse().ok()).unwrap_or(600),
                    ),
                    // There was none: turn it off again.
                    None => {
                        let _ = self
                            .shell
                            .run("reg", &["delete", WIN_DESKTOP, "/v", "SCRNSAVE.EXE", "/f"]);
                        self.reg_set("ScreenSaveActive", "0")
                    }
                }
            }
            Os::Linux => Ok(()),
        }
    }
}
