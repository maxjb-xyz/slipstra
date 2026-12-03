//! Saved Wi-Fi networks. Item `wifi:<name>`, value `{ "ssid", "security", "password" }`
//! (the agent reads the password when the person turns a network on; see
//! `slipstra_scan::wifi`).
//!
//! A network this computer already knows is left as it is, so a password changed here is
//! never overwritten. Removing the item forgets nothing. Undo forgets a network the step
//! added.
//!
//! - macOS: `networksetup -addpreferredwirelessnetworkatindex`;
//! - Windows: a WLAN profile for the current user through `netsh wlan add profile`;
//! - Linux: a NetworkManager connection through `nmcli`.

use std::sync::Arc;

use serde_json::{json, Value};
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};
use slipstra_scan::wifi::{self as scan, WifiSecret, PREFIX};

use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub struct Wifi {
    os: Os,
    shell: Arc<dyn Shell>,
}

impl Wifi {
    pub fn new(os: Os, shell: Arc<dyn Shell>) -> Self {
        Self { os, shell }
    }

    fn secret(item: &Item) -> std::result::Result<WifiSecret, String> {
        let text = |k: &str| item.value.get(k).and_then(Value::as_str);
        let ssid = text("ssid").filter(|s| !s.is_empty() && s.len() <= 32 && !s.contains('\0'));
        let ssid = ssid.ok_or_else(|| format!("{} has no network name", item.id))?;
        let security = text("security").unwrap_or("wpa-psk");
        if !matches!(security, "open" | "wpa-psk" | "sae") {
            return Err(format!(
                "{ssid} uses security Slipstra can't set up ({security})"
            ));
        }
        let password = text("password").map(str::to_string);
        if security != "open"
            && !password
                .as_deref()
                .is_some_and(|p| (8..=63).contains(&p.len()) && !p.contains('\0'))
        {
            return Err(format!("{ssid} needs its password"));
        }
        Ok(WifiSecret {
            ssid: ssid.to_string(),
            security: security.to_string(),
            password,
        })
    }

    fn run(&self) -> impl Fn(&str, &[String]) -> Option<String> + '_ {
        |cmd, args| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = self.shell.run(cmd, &args).ok()?;
            out.success.then_some(out.stdout)
        }
    }

    fn program(&self) -> &'static str {
        match self.os {
            Os::Macos => "networksetup",
            Os::Windows => "netsh",
            Os::Linux => "nmcli",
        }
    }

    fn mac_device(&self) -> Option<String> {
        scan::mac_device(&self.run())
    }

    /// Whether this computer already knows a network called `ssid`.
    fn known(&self, ssid: &str) -> bool {
        scan::scan(self.os, self.run())
            .iter()
            .any(|n| n.name == ssid)
    }

    fn add(&self, s: &WifiSecret) -> Result<()> {
        match self.os {
            Os::Macos => {
                let dev = self
                    .mac_device()
                    .ok_or_else(|| failed("this Mac has no Wi-Fi"))?;
                // networksetup has no WPA3 Personal type; WPA3 networks take WPA2 joins.
                let kind = if s.security == "open" { "OPEN" } else { "WPA2" };
                let mut args = vec![
                    "-addpreferredwirelessnetworkatindex",
                    &dev,
                    &s.ssid,
                    "0",
                    kind,
                ];
                if let Some(pw) = &s.password {
                    args.push(pw);
                }
                self.shell.run_ok("networksetup", &args)?;
            }
            Os::Windows => {
                let dir =
                    std::env::temp_dir().join(format!("slipstra-wifi-{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&dir)?;
                let file = dir.join("profile.xml");
                std::fs::write(&file, scan::windows_profile(s))?;
                let path = format!("filename={}", file.display());
                let result = self
                    .shell
                    .run_ok("netsh", &["wlan", "add", "profile", &path, "user=current"]);
                let _ = std::fs::remove_dir_all(&dir);
                result?;
            }
            Os::Linux => {
                let mut args = vec![
                    "connection",
                    "add",
                    "type",
                    "wifi",
                    "con-name",
                    &s.ssid,
                    "ssid",
                    &s.ssid,
                ];
                if let Some(pw) = &s.password {
                    let mgmt = if s.security == "sae" {
                        "sae"
                    } else {
                        "wpa-psk"
                    };
                    args.extend(["wifi-sec.key-mgmt", mgmt, "wifi-sec.psk", pw]);
                }
                self.shell.run_ok("nmcli", &args)?;
            }
        }
        Ok(())
    }

    fn forget(&self, ssid: &str) -> Result<()> {
        match self.os {
            Os::Macos => {
                let dev = self
                    .mac_device()
                    .ok_or_else(|| failed("this Mac has no Wi-Fi"))?;
                self.shell.run_ok(
                    "networksetup",
                    &["-removepreferredwirelessnetwork", &dev, ssid],
                )?;
            }
            Os::Windows => {
                let name = format!("name={ssid}");
                self.shell
                    .run_ok("netsh", &["wlan", "delete", "profile", &name])?;
            }
            Os::Linux => {
                self.shell
                    .run_ok("nmcli", &["connection", "delete", "id", ssid])?;
            }
        }
        Ok(())
    }
}

impl Applier for Wifi {
    fn name(&self) -> &'static str {
        "wifi"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::Wifi && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = item
            .value
            .get("ssid")
            .and_then(Value::as_str)
            .unwrap_or_else(|| item.id.trim_start_matches(PREFIX));
        match action {
            Action::Remove => format!("stop syncing the Wi-Fi network {name} (kept here)"),
            _ => format!("join the Wi-Fi network {name} automatically"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        if *action == Action::Remove {
            return Ok(());
        }
        Self::secret(item)?;
        if !self.shell.has(self.program()) {
            return Err(format!(
                "{} isn't available on this computer",
                self.program()
            ));
        }
        let has_wifi = match self.os {
            Os::Macos => self.mac_device().is_some(),
            // Without a Wi-Fi adapter the WLAN service isn't running and this fails.
            Os::Windows => self.run()(
                "netsh",
                &["wlan".into(), "show".into(), "interfaces".into()],
            )
            .is_some(),
            Os::Linux => true,
        };
        if !has_wifi {
            return Err("this computer has no Wi-Fi".into());
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let s = Self::secret(item).map_err(failed)?;
        Ok(json!({ "known": self.known(&s.ssid) }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let s = Self::secret(item).map_err(failed)?;
        if self.known(&s.ssid) {
            // Already here: keep this computer's own copy.
            return Ok(());
        }
        self.add(&s)
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let s = Self::secret(item).map_err(failed)?;
        if before.get("known").and_then(Value::as_bool) == Some(false) && self.known(&s.ssid) {
            self.forget(&s.ssid)?;
        }
        Ok(())
    }
}
