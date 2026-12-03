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
    /// A macOS preference that holds a number, like the trackpad's speed.
    DefaultsFloat {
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
    /// Only means something with a touchpad: skipped on a computer known to have none.
    pub touchpad: bool,
    /// Carries a number (`{ "value": "1.5" }`) instead of on or off. Numbers don't mean the
    /// same between systems, so these only go to computers on the same OS.
    pub number: bool,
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
        touchpad: false,
        number: false,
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
        touchpad: false,
        number: false,
    },
    Setting {
        id: "natural-scrolling",
        label: "Natural scrolling on the touchpad",
        // Windows keeps it per touchpad driver. On a Mac this one switch covers mice too:
        // macOS has no separate one, so a mouse can't be set apart there.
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
        touchpad: true,
        number: false,
    },
    Setting {
        id: "tap-to-click",
        label: "Tap to click on the touchpad",
        // Windows keeps it per touchpad driver.
        windows: &[],
        macos: &[Write {
            store: Store::Defaults {
                domain: "com.apple.AppleMultitouchTrackpad",
                key: "Clicking",
            },
            on: "1",
            off: "0",
            missing: Some(false),
        }],
        linux: &[Write {
            store: Store::Gsettings {
                schema: "org.gnome.desktop.peripherals.touchpad",
                key: "tap-to-click",
            },
            on: "true",
            off: "false",
            missing: None,
        }],
        touchpad: true,
        number: false,
    },
    Setting {
        id: "touchpad-speed",
        label: "Touchpad speed",
        // Windows keeps it per touchpad driver.
        windows: &[],
        macos: &[Write {
            store: Store::DefaultsFloat {
                domain: "NSGlobalDomain",
                key: "com.apple.trackpad.scaling",
            },
            on: "",
            off: "",
            missing: None,
        }],
        linux: &[Write {
            store: Store::Gsettings {
                schema: "org.gnome.desktop.peripherals.touchpad",
                key: "speed",
            },
            on: "",
            off: "",
            missing: None,
        }],
        touchpad: true,
        number: true,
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
        touchpad: false,
        number: false,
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
            Store::Defaults { domain, key } | Store::DefaultsFloat { domain, key } => {
                ("defaults", strings(&["read", domain, key]))
            }
            Store::Registry { key, value, .. } => ("reg", strings(&["query", key, "/v", value])),
        }
    }

    /// The value from the read command's output; `None` when it isn't set.
    pub fn parse(&self, out: &str) -> Option<String> {
        match self {
            Store::Gsettings { .. } | Store::Defaults { .. } | Store::DefaultsFloat { .. } => {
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
            Store::DefaultsFloat { domain, key } => {
                ("defaults", strings(&["write", domain, key, "-float", raw]))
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
            Store::Defaults { domain, key } | Store::DefaultsFloat { domain, key } => {
                ("defaults", strings(&["delete", domain, key]))
            }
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
    /// The number, for settings that carry one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// A number as `defaults` or `gsettings` prints it, if it is one. Numbers are all a number
/// setting accepts, from the scan or from another computer.
pub fn number(raw: &str) -> Option<String> {
    let raw = raw.trim();
    raw.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .map(|_| raw.to_string())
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
            if s.number {
                let value = values.first()?.as_deref().and_then(number)?;
                return Some(SettingState {
                    id: s.id.to_string(),
                    on: true,
                    value: Some(value),
                });
            }
            state(writes, &values).map(|on| SettingState {
                id: s.id.to_string(),
                on,
                value: None,
            })
        })
        .collect()
}

/// Whether this computer has a touchpad, where that can be told for sure: on Linux from
/// udev's `ID_INPUT_TOUCHPAD` (what libinput goes by), or failing that the input device
/// names. `None` on macOS and Windows, where touchpad settings are kept and written whether
/// or not one is plugged in, so writing them is harmless.
pub fn has_touchpad() -> Option<bool> {
    if cfg!(target_os = "linux") {
        Some(linux_touchpad(
            std::path::Path::new("/run/udev/data"),
            std::fs::read_to_string("/proc/bus/input/devices")
                .ok()
                .as_deref(),
        ))
    } else {
        None
    }
}

fn linux_touchpad(udev: &std::path::Path, devices: Option<&str>) -> bool {
    let from_udev = std::fs::read_dir(udev).ok().map(|dir| {
        dir.flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("c13:"))
            .any(|e| {
                std::fs::read_to_string(e.path())
                    .is_ok_and(|t| t.lines().any(|l| l == "E:ID_INPUT_TOUCHPAD=1"))
            })
    });
    if from_udev == Some(true) {
        return true;
    }
    devices.is_some_and(|d| {
        d.lines().filter(|l| l.starts_with("N: Name=")).any(|l| {
            let l = l.to_lowercase();
            l.contains("touchpad") || l.contains("trackpad")
        })
    })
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
        let has = |id: &str, on| {
            got.contains(&SettingState {
                id: id.into(),
                on,
                value: None,
            })
        };
        assert!(has("show-file-extensions", true));
        assert!(has("show-hidden-files", false));
        assert!(has("natural-scrolling", true));
        assert!(!got.iter().any(|s| s.id == "clock-24h"));
        // A number setting with nothing set isn't offered.
        assert!(!got.iter().any(|s| s.id == "touchpad-speed"));
    }

    #[test]
    fn reads_numbers() {
        let got = scan(Os::Linux, |_, args| match args[2].as_str() {
            "speed" => Some("0.29411764705882359\n".into()),
            _ => None,
        });
        let speed = got.iter().find(|s| s.id == "touchpad-speed").unwrap();
        assert_eq!(speed.value.as_deref(), Some("0.29411764705882359"));
        assert_eq!(number(" 1.5\n"), Some("1.5".into()));
        assert_eq!(number("'24h'"), None);
        assert_eq!(number("NaN"), None);
        let mac = find("setting:touchpad-speed").unwrap().on(Os::Macos)[0].store;
        assert_eq!(
            mac.write("1.5").1,
            [
                "write",
                "NSGlobalDomain",
                "com.apple.trackpad.scaling",
                "-float",
                "1.5"
            ]
        );
    }

    #[test]
    fn finds_touchpads() {
        let d = tempfile::tempdir().unwrap();
        let mouse = "N: Name=\"Logitech USB Receiver\"\nH: Handlers=mouse0\n";
        assert!(!linux_touchpad(d.path(), Some(mouse)));
        let laptop = "N: Name=\"SynPS/2 Synaptics TouchPad\"\n";
        assert!(linux_touchpad(d.path(), Some(laptop)));
        std::fs::write(
            d.path().join("c13:70"),
            "E:ID_INPUT=1\nE:ID_INPUT_TOUCHPAD=1\n",
        )
        .unwrap();
        assert!(linux_touchpad(d.path(), Some(mouse)));
        assert!(!linux_touchpad(std::path::Path::new("/nope"), None));
    }
}
