//! OS settings that mean the same on Windows, macOS and Linux, each stored in that OS's own
//! way. The same table drives the scan (what's on here) and the applier in `slipstra-apply`
//! (turning it on elsewhere), so the two can't drift apart.
//!
//! Item `setting:<id>`, value `{ "on": true }`. Each setting lists, per OS, the values to
//! write; a setting with nothing for an OS is skipped there.

use slipstra_core::Os;

/// Where one value lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    /// GNOME's settings, through `gsettings`. Values as `gsettings get` prints them:
    /// `true`, `'24h'`.
    Gsettings {
        schema: &'static str,
        key: &'static str,
    },
    /// macOS preferences, through `defaults`. Values `1` and `0`, written as booleans.
    Defaults {
        domain: &'static str,
        key: &'static str,
    },
    /// A Windows registry value under `HKCU`, through `reg`. DWORDs as decimal text.
    Registry {
        key: &'static str,
        value: &'static str,
        dword: bool,
    },
}

/// One value a setting writes, with what it holds when the setting is on and off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Write {
    pub store: Store,
    pub on: &'static str,
    pub off: &'static str,
    /// What it means when the value isn't set at all, if that's known.
    pub missing: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub id: &'static str,
    /// What the person sees, e.g. "Show file extensions".
    pub label: &'static str,
    pub windows: &'static [Write],
    pub macos: &'static [Write],
    pub linux: &'static [Write],
}

impl Setting {
    pub fn on(&self, os: Os) -> &'static [Write] {
        match os {
            Os::Windows => self.windows,
            Os::Macos => self.macos,
            Os::Linux => self.linux,
        }
    }

    pub fn item_id(&self) -> String {
        format!("{PREFIX}{}", self.id)
    }
}

pub const PREFIX: &str = "setting:";

const EXPLORER: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const INTERNATIONAL: &str = r"HKCU\Control Panel\International";

pub const SETTINGS: &[Setting] = &[
    Setting {
        id: "show-file-extensions",
        label: "Show file extensions",
        windows: &[Write {
            store: Store::Registry {
                key: EXPLORER,
                value: "HideFileExt",
                dword: true,
            },
            on: "0",
            off: "1",
            missing: Some(false),
        }],
        macos: &[Write {
            store: Store::Defaults {
                domain: "NSGlobalDomain",
                key: "AppleShowAllExtensions",
            },
            on: "1",
            off: "0",
            missing: Some(false),
        }],
        // GNOME's Files always shows them.
        linux: &[],
    },
    Setting {
        id: "show-hidden-files",
        label: "Show hidden files",
        windows: &[Write {
            store: Store::Registry {
                key: EXPLORER,
                value: "Hidden",
                dword: true,
            },
            on: "1",
            off: "2",
            missing: Some(false),
        }],
        macos: &[Write {
            store: Store::Defaults {
                domain: "com.apple.finder",
                key: "AppleShowAllFiles",
            },
            on: "1",
            off: "0",
            missing: Some(false),
        }],
        linux: &[Write {
            store: Store::Gsettings {
                schema: "org.gtk.gtk4.Settings.FileChooser",
                key: "show-hidden",
            },
            on: "true",
            off: "false",
            missing: None,
        }],
    },
    Setting {
        id: "natural-scrolling",
        label: "Natural scrolling on the touchpad",
        // Windows keeps it per touchpad driver.
        windows: &[],
        macos: &[Write {
            store: Store::Defaults {
                domain: "NSGlobalDomain",
                key: "com.apple.swipescrolldirection",
            },
            on: "1",
            off: "0",
            missing: Some(true),
        }],
        linux: &[Write {
            store: Store::Gsettings {
                schema: "org.gnome.desktop.peripherals.touchpad",
                key: "natural-scroll",
            },
            on: "true",
            off: "false",
            missing: None,
        }],
    },
    Setting {
        id: "clock-24h",
        label: "24-hour clock",
        windows: &[
            Write {
                store: Store::Registry {
                    key: INTERNATIONAL,
                    value: "sShortTime",
                    dword: false,
                },
                on: "HH:mm",
                off: "h:mm tt",
                missing: None,
            },
            Write {
                store: Store::Registry {
                    key: INTERNATIONAL,
                    value: "sTimeFormat",
                    dword: false,
                },
                on: "HH:mm:ss",
                off: "h:mm:ss tt",
                missing: None,
            },
        ],
        macos: &[Write {
            store: Store::Defaults {
                domain: "NSGlobalDomain",
                key: "AppleICUForce24HourTime",
            },
            on: "1",
            off: "0",
            missing: None,
        }],
        linux: &[Write {
            store: Store::Gsettings {
                schema: "org.gnome.desktop.interface",
                key: "clock-format",
            },
            on: "'24h'",
            off: "'12h'",
            missing: None,
        }],
    },
];

pub fn find(item_id: &str) -> Option<&'static Setting> {
    let id = item_id.strip_prefix(PREFIX)?;
    SETTINGS.iter().find(|s| s.id == id)
}

/// A command: program and arguments.
pub type Command = (&'static str, Vec<String>);

impl Store {
    /// The command that prints the value.
    pub fn read(&self) -> Command {
        match *self {
            Store::Gsettings { schema, key } => ("gsettings", strings(&["get", schema, key])),
            Store::Defaults { domain, key } => ("defaults", strings(&["read", domain, key])),
            Store::Registry { key, value, .. } => ("reg", strings(&["query", key, "/v", value])),
        }
    }

    /// The value from the read command's output; `None` when it isn't set.
    pub fn parse(&self, out: &str) -> Option<String> {
        match self {
            Store::Gsettings { .. } | Store::Defaults { .. } => {
                Some(out.trim().to_string()).filter(|s| !s.is_empty())
            }
            Store::Registry { dword, .. } => {
                let kind = if *dword { "REG_DWORD" } else { "REG_SZ" };
                let line = out.lines().find(|l| l.contains(kind))?;
                let rest = line.split_once(kind)?.1.trim();
                if *dword {
                    let hex = rest.strip_prefix("0x")?;
                    u32::from_str_radix(hex, 16).ok().map(|n| n.to_string())
                } else {
                    Some(rest.to_string())
                }
            }
        }
    }

    /// The command that sets the value.
    pub fn write(&self, raw: &str) -> Command {
        match *self {
            Store::Gsettings { schema, key } => ("gsettings", strings(&["set", schema, key, raw])),
            Store::Defaults { domain, key } => {
                let b = if raw == "1" { "true" } else { "false" };
                ("defaults", strings(&["write", domain, key, "-bool", b]))
            }
            Store::Registry { key, value, dword } => {
                let kind = if dword { "REG_DWORD" } else { "REG_SZ" };
                (
                    "reg",
                    strings(&["add", key, "/v", value, "/t", kind, "/d", raw, "/f"]),
                )
            }
        }
    }

    /// The command that clears the value, back to the OS default.
    pub fn clear(&self) -> Command {
        match *self {
            Store::Gsettings { schema, key } => ("gsettings", strings(&["reset", schema, key])),
            Store::Defaults { domain, key } => ("defaults", strings(&["delete", domain, key])),
            Store::Registry { key, value, .. } => {
                ("reg", strings(&["delete", key, "/v", value, "/f"]))
            }
        }
    }
}

fn strings(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

/// Whether the setting is on, from each value as read (`None`: not set). `None` when the
/// values don't add up to on or off, e.g. a custom Windows time format.
pub fn state(writes: &[Write], values: &[Option<String>]) -> Option<bool> {
    let mut all = writes.iter().zip(values).map(|(w, v)| match v.as_deref() {
        Some(v) if v == w.on => Some(true),
        Some(v) if v == w.off => Some(false),
        Some(_) => None,
        None => w.missing,
    });
    let first = all.next()??;
    all.all(|s| s == Some(first)).then_some(first)
}

/// A setting as it is on this computer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SettingState {
    pub id: String,
    pub on: bool,
}

/// Each setting this OS has, with whether it's on here; settings that can't be read are
/// left out. `run` runs a command and returns its output when it succeeds.
pub fn scan(os: Os, run: impl Fn(&str, &[String]) -> Option<String>) -> Vec<SettingState> {
    SETTINGS
        .iter()
        .filter_map(|s| {
            let writes = s.on(os);
            if writes.is_empty() {
                return None;
            }
            let values: Vec<Option<String>> = writes
                .iter()
                .map(|w| {
                    let (cmd, args) = w.store.read();
                    run(cmd, &args).and_then(|out| w.store.parse(&out))
                })
                .collect();
            state(writes, &values).map(|on| SettingState {
                id: s.id.to_string(),
                on,
            })
        })
        .collect()
}

/// Run a command on this computer, for [`scan`].
pub fn run_here(cmd: &str, args: &[String]) -> Option<String> {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let out = c.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_every_setting_works_somewhere() {
        let mut ids: Vec<&str> = SETTINGS.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), SETTINGS.len());
        for s in SETTINGS {
            let oses = [Os::Windows, Os::Macos, Os::Linux];
            assert!(
                oses.iter().filter(|o| !s.on(**o).is_empty()).count() >= 2,
                "{}",
                s.id
            );
        }
        assert_eq!(find("setting:clock-24h").unwrap().label, "24-hour clock");
        assert!(find("setting:nope").is_none());
    }

    #[test]
    fn reads_each_store() {
        let reg = Store::Registry {
            key: EXPLORER,
            value: "HideFileExt",
            dword: true,
        };
        assert_eq!(
            reg.parse("\r\nHKEY_CURRENT_USER\\...\r\n    HideFileExt    REG_DWORD    0x1\r\n"),
            Some("1".into())
        );
        let sz = Store::Registry {
            key: INTERNATIONAL,
            value: "sShortTime",
            dword: false,
        };
        assert_eq!(
            sz.parse("    sShortTime    REG_SZ    h:mm tt\r\n"),
            Some("h:mm tt".into())
        );
        let g = Store::Gsettings {
            schema: "a",
            key: "b",
        };
        assert_eq!(g.parse("'24h'\n"), Some("'24h'".into()));
        let d = Store::Defaults {
            domain: "NSGlobalDomain",
            key: "AppleShowAllExtensions",
        };
        assert_eq!(
            d.write("1").1,
            [
                "write",
                "NSGlobalDomain",
                "AppleShowAllExtensions",
                "-bool",
                "true"
            ]
        );
    }

    #[test]
    fn works_out_on_or_off() {
        let clock = find("setting:clock-24h").unwrap();
        let w = clock.on(Os::Windows);
        let some = |s: &str| Some(s.to_string());
        assert_eq!(state(w, &[some("HH:mm"), some("HH:mm:ss")]), Some(true));
        assert_eq!(
            state(w, &[some("h:mm tt"), some("h:mm:ss tt")]),
            Some(false)
        );
        assert_eq!(state(w, &[some("HH:mm"), some("h:mm:ss tt")]), None);
        assert_eq!(state(w, &[some("H.mm"), some("H.mm.ss")]), None);
        let ext = find("setting:show-file-extensions").unwrap();
        assert_eq!(state(ext.on(Os::Macos), &[None]), Some(false));

        let got = scan(Os::Macos, |_, args| {
            (args[2] == "AppleShowAllExtensions").then(|| "1\n".to_string())
        });
        let has = |id: &str, on| got.contains(&SettingState { id: id.into(), on });
        assert!(has("show-file-extensions", true));
        assert!(has("show-hidden-files", false));
        assert!(has("natural-scrolling", true));
        assert!(!got.iter().any(|s| s.id == "clock-24h"));
    }
}
