//! The default browser. Item `browser:default`, value `{ "browser": "chrome" }`; the table of
//! browsers is in `slipstra_scan::default_browser`, shared with the scan.
//!
//! Linux changes it quietly through `xdg-settings`. macOS shows its own "Use Chrome?" prompt
//! for any app that changes it, and Windows only lets the person change it in Settings, so
//! on those two the step changes nothing in the background: the post-Move brief and the
//! Overview ask instead, with a button that brings up the system's prompt ([`ask`]). The
//! step waits until the browser is installed here (apps install first).
//!
//! Removing the item leaves the default as it is. Undo puts back the one before (Linux).

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Item, Os};
use slipstra_scan::default_browser::{self as table, Browser, ITEM_ID};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub struct DefaultBrowser {
    os: Os,
    shell: Arc<dyn Shell>,
    home: PathBuf,
    /// Where `.desktop` files are looked for on Linux; the usual places when unset.
    app_dirs: Option<Vec<PathBuf>>,
}

impl DefaultBrowser {
    pub fn new(os: Os, shell: Arc<dyn Shell>, home: PathBuf) -> Self {
        Self {
            os,
            shell,
            home,
            app_dirs: None,
        }
    }

    /// Look for `.desktop` files only in `dirs` (tests: not this computer's own apps).
    pub fn with_app_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.app_dirs = Some(dirs);
        self
    }

    fn browser(item: &Item) -> std::result::Result<&'static Browser, String> {
        let key = item
            .value
            .get("browser")
            .and_then(Value::as_str)
            .ok_or("the default browser item has no browser")?;
        table::find(key).ok_or_else(|| format!("Slipstra doesn't know the browser {key}"))
    }

    fn linux_dirs(&self) -> Vec<PathBuf> {
        self.app_dirs
            .clone()
            .unwrap_or_else(|| table::linux_app_dirs(&self.home))
    }

    /// Whether `b` is installed here.
    pub fn installed(&self, b: &Browser) -> bool {
        match self.os {
            Os::Linux => table::linux_desktop_here(b, &self.linux_dirs()).is_some(),
            Os::Macos => match b.mac_app {
                // Safari comes with every Mac.
                None => b.mac_bundle.is_some(),
                Some(app) => [
                    PathBuf::from("/Applications"),
                    self.home.join("Applications"),
                ]
                .iter()
                .any(|d| d.join(app).exists()),
            },
            Os::Windows => registered(self.shell.as_ref(), b).is_some(),
        }
    }

    /// The default browser here, if it's one Slipstra knows.
    pub fn current(&self) -> Option<&'static Browser> {
        table::scan(self.os, &self.home, |cmd, args| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = self.shell.run(cmd, &args).ok()?;
            out.success.then_some(out.stdout)
        })
    }

    /// Bring up the system's own way to make `b` the default: the "Use Chrome?" prompt on
    /// a Mac, the browser's page in Settings > Default apps on Windows. Linux just sets it.
    pub fn ask(&self, b: &Browser) -> Result<()> {
        match self.os {
            Os::Macos => {
                let id = b
                    .mac_bundle
                    .ok_or_else(|| failed(format!("{} isn't on macOS", b.name)))?;
                self.shell
                    .run_ok("osascript", &["-l", "JavaScript", "-e", &mac_script(id)])?;
                Ok(())
            }
            Os::Windows => {
                let uri = match registered(self.shell.as_ref(), b) {
                    Some((machine, name)) => format!(
                        "ms-settings:defaultapps?{}={}",
                        if machine {
                            "registeredAppMachine"
                        } else {
                            "registeredAppUser"
                        },
                        encode(&name)
                    ),
                    None => "ms-settings:defaultapps".into(),
                };
                self.shell
                    .launch("explorer.exe", &[&uri], std::time::Duration::from_secs(2))
                    .map_err(|e| failed(format!("couldn't open Settings: {e}")))?;
                Ok(())
            }
            Os::Linux => self.set_linux(b),
        }
    }

    fn set_linux(&self, b: &Browser) -> Result<()> {
        let desktop = table::linux_desktop_here(b, &self.linux_dirs())
            .ok_or_else(|| failed(format!("{} isn't installed here", b.name)))?;
        self.shell
            .run_ok("xdg-settings", &["set", "default-web-browser", desktop])?;
        Ok(())
    }
}

/// JavaScript for Automation that asks LaunchServices to open web links with `bundle_id`.
/// macOS then asks the person to confirm.
pub fn mac_script(bundle_id: &str) -> String {
    format!(
        "ObjC.import('CoreServices'); ['http', 'https'].forEach(function (s) {{ $.LSSetDefaultHandlerForURLScheme($(s), $('{bundle_id}')); }});"
    )
}

/// The name `b` is registered under in `RegisteredApplications`, and whether it's the
/// machine-wide (`HKLM`) one.
fn registered(shell: &dyn Shell, b: &Browser) -> Option<(bool, String)> {
    let prefix = b.win_registered?;
    for (machine, hive) in [(false, "HKCU"), (true, "HKLM")] {
        let key = format!(r"{hive}\Software\RegisteredApplications");
        let Ok(out) = shell.run("reg", &["query", &key]) else {
            continue;
        };
        if !out.success {
            continue;
        }
        let found = out.stdout.lines().find_map(|l| {
            let name = l.split_once("REG_SZ")?.0.trim();
            name.starts_with(prefix).then(|| name.to_string())
        });
        if let Some(name) = found {
            return Some((machine, name));
        }
    }
    None
}

/// Percent-encode for a URI query value.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl Applier for DefaultBrowser {
    fn name(&self) -> &'static str {
        "default_browser"
    }

    fn handles(&self, item: &Item) -> bool {
        item.id == ITEM_ID
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = Self::browser(item).map_or("the browser", |b| b.name);
        match (action, self.os) {
            (Action::Remove, _) => "stop syncing the default browser (left as it is)".into(),
            (_, Os::Linux) => format!("make {name} the default browser"),
            _ => format!("ask you to make {name} your default browser"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        let b = Self::browser(item)?;
        if !b.on(self.os) {
            return Err(format!("{} isn't available on this system", b.name));
        }
        if !self.installed(b) {
            return Err(format!("{} isn't installed here", b.name));
        }
        if self.os == Os::Linux && !self.shell.has("xdg-settings") {
            return Err("xdg-settings isn't available on this computer".into());
        }
        Ok(())
    }

    fn capture(&self, _item: &Item) -> Result<Value> {
        if self.os != Os::Linux {
            return Ok(Value::Null);
        }
        let out = self
            .shell
            .run("xdg-settings", &["get", "default-web-browser"]);
        Ok(match out {
            Ok(o) if o.success && !o.stdout.trim().is_empty() => {
                json!({ "desktop": o.stdout.trim() })
            }
            _ => Value::Null,
        })
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let b = Self::browser(item).map_err(failed)?;
        match self.os {
            Os::Linux => self.set_linux(b),
            // The person confirms it themselves, from the brief or the Overview.
            _ => Ok(()),
        }
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, _item: &Item, before: &Value) -> Result<()> {
        if let Some(desktop) = before.get("desktop").and_then(Value::as_str) {
            self.shell
                .run_ok("xdg-settings", &["set", "default-web-browser", desktop])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_names() {
        assert_eq!(encode("Google Chrome"), "Google%20Chrome");
        assert_eq!(
            encode("Firefox-308046B0AF4A39CB"),
            "Firefox-308046B0AF4A39CB"
        );
        assert!(mac_script("com.google.chrome").contains("$('com.google.chrome')"));
    }
}
