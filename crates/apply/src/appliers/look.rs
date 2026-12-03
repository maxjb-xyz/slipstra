//! Dark mode. Item `look:dark-mode`, value `{ "dark": true }`.
//!
//! On Linux: KDE Plasma's color scheme (Breeze Dark or Breeze Light) where Plasma is, else
//! GNOME's color-scheme setting, which GNOME, Cinnamon, Budgie and others read.
//!
//! Removing the item from a profile leaves the current look alone: it only stops syncing.

use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const ITEM_ID: &str = "look:dark-mode";

const GNOME_SCHEMA: &str = "org.gnome.desktop.interface";
const WIN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const WIN_VALUES: [&str; 2] = ["AppsUseLightTheme", "SystemUsesLightTheme"];

/// Linux desktops whose look settings Slipstra knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Desktop {
    Kde,
    Gnome,
}

pub struct DarkMode {
    os: Os,
    shell: Arc<dyn Shell>,
}

impl DarkMode {
    pub fn new(os: Os, shell: Arc<dyn Shell>) -> Self {
        Self { os, shell }
    }

    fn wanted(item: &Item) -> Result<bool> {
        item.value
            .get("dark")
            .and_then(Value::as_bool)
            .ok_or_else(|| failed("look:dark-mode needs a true/false \"dark\" value"))
    }

    fn desktop(&self) -> Option<Desktop> {
        linux_desktop(self.shell.as_ref())
    }

    fn kde_scheme(&self) -> Option<String> {
        kde_read(self.shell.as_ref(), "kdeglobals", "General", "ColorScheme")
    }

    fn set_kde(&self, scheme: &str) -> Result<()> {
        self.shell
            .run_ok("plasma-apply-colorscheme", &[scheme])
            .map(drop)
    }

    fn set_dark(&self, dark: bool) -> Result<()> {
        match self.os {
            Os::Linux if self.desktop() == Some(Desktop::Kde) => {
                self.set_kde(if dark { "BreezeDark" } else { "BreezeLight" })
            }
            Os::Linux => self.set_gnome(if dark { "prefer-dark" } else { "default" }),
            Os::Macos => self.set_mac(dark),
            Os::Windows => {
                let light = if dark { 0 } else { 1 };
                self.set_windows(&[light, light])
            }
        }
    }

    fn set_gnome(&self, scheme: &str) -> Result<()> {
        self.shell
            .run_ok("gsettings", &["set", GNOME_SCHEMA, "color-scheme", scheme])
            .map(drop)
    }

    fn set_mac(&self, dark: bool) -> Result<()> {
        let script = format!(
            "tell application \"System Events\" to tell appearance preferences to set dark mode to {dark}"
        );
        self.shell.run_ok("osascript", &["-e", &script]).map(drop)
    }

    fn set_windows(&self, values: &[u32]) -> Result<()> {
        for (name, v) in WIN_VALUES.iter().zip(values) {
            let data = v.to_string();
            self.shell.run_ok(
                "reg",
                &[
                    "add",
                    WIN_KEY,
                    "/v",
                    name,
                    "/t",
                    "REG_DWORD",
                    "/d",
                    &data,
                    "/f",
                ],
            )?;
        }
        Ok(())
    }

    fn read_windows(&self, name: &str) -> Option<u32> {
        let out = self
            .shell
            .run_ok("reg", &["query", WIN_KEY, "/v", name])
            .ok()?;
        parse_reg_dword(&out)
    }
}

/// Plasma when its color scheme tool is here (checked first: Plasma also has GNOME's
/// settings for GTK apps, but doesn't follow them), else GNOME when its settings answer.
pub(crate) fn linux_desktop(shell: &dyn Shell) -> Option<Desktop> {
    if shell.has("plasma-apply-colorscheme") {
        Some(Desktop::Kde)
    } else if shell
        .run("gsettings", &["get", GNOME_SCHEMA, "color-scheme"])
        .is_ok_and(|o| o.success)
    {
        Some(Desktop::Gnome)
    } else {
        None
    }
}

/// A KDE config value (`kreadconfig6`, or 5 on Plasma 5), if it's set.
pub(crate) fn kde_read(shell: &dyn Shell, file: &str, group: &str, key: &str) -> Option<String> {
    let read = ["kreadconfig6", "kreadconfig5"]
        .into_iter()
        .find(|p| shell.has(p))?;
    let out = shell
        .run_ok(read, &["--file", file, "--group", group, "--key", key])
        .ok()?;
    Some(out.trim().to_string()).filter(|s| !s.is_empty())
}

/// Set a KDE config value, or delete it when `value` is None.
pub(crate) fn kde_write(
    shell: &dyn Shell,
    file: &str,
    group: &str,
    key: &str,
    value: Option<&str>,
) -> Result<()> {
    let write = ["kwriteconfig6", "kwriteconfig5"]
        .into_iter()
        .find(|p| shell.has(p))
        .ok_or_else(|| failed("KDE's kwriteconfig isn't here"))?;
    let mut args = vec!["--file", file, "--group", group, "--key", key];
    match value {
        Some(v) => args.push(v),
        None => args.push("--delete"),
    }
    shell.run_ok(write, &args).map(drop)
}

/// `    AppsUseLightTheme    REG_DWORD    0x0` → 0
pub fn parse_reg_dword(out: &str) -> Option<u32> {
    let hex = out
        .lines()
        .find(|l| l.contains("REG_DWORD"))?
        .split_whitespace()
        .last()?
        .strip_prefix("0x")?;
    u32::from_str_radix(hex, 16).ok()
}

impl Applier for DarkMode {
    fn name(&self) -> &'static str {
        "look"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Look && item.id == ITEM_ID
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        match (action, Self::wanted(item)) {
            (Action::Remove, _) => "stop syncing light/dark mode (left as it is)".into(),
            (_, Ok(true)) => "switch to dark mode".into(),
            (_, Ok(false)) => "switch to light mode".into(),
            (_, Err(_)) => "set light/dark mode".into(),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        Self::wanted(item).map_err(|e| e.to_string())?;
        if self.os == Os::Linux && self.desktop().is_none() {
            return Err(
                "Slipstra doesn't know this desktop's light and dark setting yet (it knows KDE Plasma and GNOME)"
                    .into(),
            );
        }
        Ok(())
    }

    fn capture(&self, _item: &Item) -> Result<Value> {
        Ok(match self.os {
            Os::Linux if self.desktop() == Some(Desktop::Kde) => {
                json!({ "kdeColorScheme": self.kde_scheme().unwrap_or_else(|| "BreezeLight".into()) })
            }
            Os::Linux => {
                let raw = self
                    .shell
                    .run_ok("gsettings", &["get", GNOME_SCHEMA, "color-scheme"])?;
                json!({ "gnomeColorScheme": raw.trim().trim_matches('\'') })
            }
            // The key only exists in dark mode, so a failed read means light.
            Os::Macos => json!({
                "dark": self
                    .shell
                    .run_ok("defaults", &["read", "-g", "AppleInterfaceStyle"])
                    .is_ok_and(|s| s.trim() == "Dark")
            }),
            Os::Windows => json!({
                "appsUseLightTheme": self.read_windows(WIN_VALUES[0]),
                "systemUsesLightTheme": self.read_windows(WIN_VALUES[1]),
            }),
        })
    }

    fn apply(&self, item: &Item) -> Result<()> {
        self.set_dark(Self::wanted(item)?)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, _item: &Item, before: &Value) -> Result<()> {
        match self.os {
            Os::Linux => {
                if let Some(scheme) = before.get("kdeColorScheme").and_then(Value::as_str) {
                    self.set_kde(scheme)
                } else if let Some(scheme) = before.get("gnomeColorScheme").and_then(Value::as_str)
                {
                    self.set_gnome(scheme)
                } else {
                    Ok(())
                }
            }
            Os::Macos => match before.get("dark").and_then(Value::as_bool) {
                Some(dark) => self.set_mac(dark),
                None => Ok(()),
            },
            Os::Windows => {
                let get = |k: &str| before.get(k).and_then(Value::as_u64).map(|v| v as u32);
                // A value that didn't exist before means Windows' default, light.
                let apps = get("appsUseLightTheme").unwrap_or(1);
                let system = get("systemUsesLightTheme").unwrap_or(1);
                self.set_windows(&[apps, system])
            }
        }
    }
}
