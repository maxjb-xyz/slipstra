//! The default web browser: which browser opens links.
//!
//! Item `browser:default`, value `{ "browser": "chrome" }`, everywhere. One table names each
//! browser the way every OS does: its macOS bundle id, the Windows ProgId it registers for
//! links and its name under `RegisteredApplications`, and its Linux `.desktop` files.
//!
//! Only Linux lets an app change the default quietly (`xdg-settings`). macOS asks the person
//! to confirm, and Windows only lets them change it in Settings, so on those two Slipstra
//! asks: the post-Move brief and the Overview show "Make Chrome your default browser" with
//! a button that brings up the system's own prompt.

use slipstra_core::Os;

pub const ITEM_ID: &str = "browser:default";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Browser {
    /// Stable key, stored in the item.
    pub key: &'static str,
    pub name: &'static str,
    /// The catalog app that installs it, if there is one.
    pub app: Option<&'static str>,
    /// macOS bundle id, lowercase as LaunchServices stores it.
    pub mac_bundle: Option<&'static str>,
    /// The `.app` folder in /Applications.
    pub mac_app: Option<&'static str>,
    /// Start of the ProgId Windows stores in `UserChoice` (Firefox adds a hash).
    pub win_progid: Option<&'static str>,
    /// Start of its value name under `RegisteredApplications`.
    pub win_registered: Option<&'static str>,
    /// `.desktop` files it installs as, most common first (package, Flatpak, Snap).
    pub linux_desktop: &'static [&'static str],
}

impl Browser {
    pub fn on(&self, os: Os) -> bool {
        match os {
            Os::Macos => self.mac_bundle.is_some(),
            Os::Windows => self.win_progid.is_some(),
            Os::Linux => !self.linux_desktop.is_empty(),
        }
    }
}

pub const BROWSERS: &[Browser] = &[
    Browser {
        key: "chrome",
        name: "Chrome",
        app: Some("google-chrome"),
        mac_bundle: Some("com.google.chrome"),
        mac_app: Some("Google Chrome.app"),
        win_progid: Some("ChromeHTML"),
        win_registered: Some("Google Chrome"),
        linux_desktop: &["google-chrome.desktop", "com.google.Chrome.desktop"],
    },
    Browser {
        key: "firefox",
        name: "Firefox",
        app: Some("firefox"),
        mac_bundle: Some("org.mozilla.firefox"),
        mac_app: Some("Firefox.app"),
        win_progid: Some("FirefoxURL"),
        win_registered: Some("Firefox"),
        linux_desktop: &[
            "firefox.desktop",
            "org.mozilla.firefox.desktop",
            "firefox_firefox.desktop",
        ],
    },
    Browser {
        key: "edge",
        name: "Edge",
        app: Some("microsoft-edge"),
        mac_bundle: Some("com.microsoft.edgemac"),
        mac_app: Some("Microsoft Edge.app"),
        win_progid: Some("MSEdgeHTM"),
        win_registered: Some("Microsoft Edge"),
        linux_desktop: &["microsoft-edge.desktop", "com.microsoft.Edge.desktop"],
    },
    Browser {
        key: "brave",
        name: "Brave",
        app: Some("brave"),
        mac_bundle: Some("com.brave.browser"),
        mac_app: Some("Brave Browser.app"),
        win_progid: Some("BraveHTML"),
        win_registered: Some("Brave"),
        linux_desktop: &["brave-browser.desktop", "com.brave.Browser.desktop"],
    },
    Browser {
        key: "vivaldi",
        name: "Vivaldi",
        app: Some("vivaldi"),
        mac_bundle: Some("com.vivaldi.vivaldi"),
        mac_app: Some("Vivaldi.app"),
        win_progid: Some("VivaldiHTM"),
        win_registered: Some("Vivaldi"),
        linux_desktop: &["vivaldi-stable.desktop", "com.vivaldi.Vivaldi.desktop"],
    },
    Browser {
        key: "chromium",
        name: "Chromium",
        app: None,
        mac_bundle: Some("org.chromium.chromium"),
        mac_app: Some("Chromium.app"),
        win_progid: Some("ChromiumHTM"),
        win_registered: Some("Chromium"),
        linux_desktop: &[
            "chromium.desktop",
            "chromium-browser.desktop",
            "org.chromium.Chromium.desktop",
            "chromium_chromium.desktop",
        ],
    },
    Browser {
        key: "safari",
        name: "Safari",
        app: None,
        mac_bundle: Some("com.apple.safari"),
        mac_app: None,
        win_progid: None,
        win_registered: None,
        linux_desktop: &[],
    },
];

pub fn find(key: &str) -> Option<&'static Browser> {
    BROWSERS.iter().find(|b| b.key == key)
}

/// A command: program and arguments.
pub type Command = (&'static str, Vec<String>);

pub const MAC_HANDLERS: &str =
    "Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist";
const WIN_CHOICE: &str =
    r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice";

/// The command that prints the default browser on `os`.
pub fn read_command(os: Os, home: &std::path::Path) -> Command {
    match os {
        Os::Macos => (
            "plutil",
            vec![
                "-extract".into(),
                "LSHandlers".into(),
                "json".into(),
                "-o".into(),
                "-".into(),
                home.join(MAC_HANDLERS).to_string_lossy().into_owned(),
            ],
        ),
        Os::Windows => (
            "reg",
            vec![
                "query".into(),
                WIN_CHOICE.into(),
                "/v".into(),
                "ProgId".into(),
            ],
        ),
        Os::Linux => (
            "xdg-settings",
            vec!["get".into(), "default-web-browser".into()],
        ),
    }
}

/// The browser in the read command's output. On macOS no `https` handler means Safari, the
/// system's own default.
pub fn parse(os: Os, out: &str) -> Option<&'static Browser> {
    match os {
        Os::Macos => {
            let handlers: serde_json::Value = serde_json::from_str(out).ok()?;
            let scheme = |s: &str| {
                handlers.as_array()?.iter().find_map(|h| {
                    (h.get("LSHandlerURLScheme")?.as_str()? == s)
                        .then(|| h.get("LSHandlerRoleAll")?.as_str())
                        .flatten()
                })
            };
            match scheme("https").or_else(|| scheme("http")) {
                Some(id) => {
                    let id = id.to_lowercase();
                    BROWSERS.iter().find(|b| b.mac_bundle == Some(id.as_str()))
                }
                None => find("safari"),
            }
        }
        Os::Windows => {
            let line = out.lines().find(|l| l.contains("REG_SZ"))?;
            let progid = line.split_once("REG_SZ")?.1.trim();
            BROWSERS
                .iter()
                .find(|b| b.win_progid.is_some_and(|p| progid.starts_with(p)))
        }
        Os::Linux => {
            let desktop = out.trim();
            BROWSERS.iter().find(|b| b.linux_desktop.contains(&desktop))
        }
    }
}

/// The default browser here, if it's one Slipstra knows. `run` runs a command and returns
/// its output when it succeeds.
pub fn scan(
    os: Os,
    home: &std::path::Path,
    run: impl Fn(&str, &[String]) -> Option<String>,
) -> Option<&'static Browser> {
    let (cmd, args) = read_command(os, home);
    match run(cmd, &args) {
        Some(out) => parse(os, &out),
        // A Mac that never changed its browser has no handler list at all: Safari.
        None if os == Os::Macos => find("safari"),
        None => None,
    }
}

/// Folders that hold `.desktop` files, user ones first.
pub fn linux_app_dirs(home: &std::path::Path) -> Vec<std::path::PathBuf> {
    vec![
        home.join(".local/share/applications"),
        home.join(".local/share/flatpak/exports/share/applications"),
        "/var/lib/flatpak/exports/share/applications".into(),
        "/var/lib/snapd/desktop/applications".into(),
        "/usr/local/share/applications".into(),
        "/usr/share/applications".into(),
    ]
}

/// The `.desktop` file `browser` is installed as here, if it's installed.
pub fn linux_desktop_here(browser: &Browser, dirs: &[std::path::PathBuf]) -> Option<&'static str> {
    browser
        .linux_desktop
        .iter()
        .copied()
        .find(|d| dirs.iter().any(|dir| dir.join(d).is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_unique_and_apps_in_catalog() {
        let catalog = slipstra_catalog::builtin();
        let mut keys: Vec<_> = BROWSERS.iter().map(|b| b.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), BROWSERS.len());
        for b in BROWSERS {
            if let Some(app) = b.app {
                assert!(catalog.contains_key(app), "{app}");
            }
            if let Some(id) = b.mac_bundle {
                assert_eq!(id, id.to_lowercase());
            }
        }
    }

    #[test]
    fn reads_mac_handlers() {
        let json = r#"[
            {"LSHandlerContentType":"public.html","LSHandlerRoleAll":"com.google.chrome"},
            {"LSHandlerURLScheme":"https","LSHandlerRoleAll":"org.mozilla.firefox","LSHandlerPreferredVersions":{"LSHandlerRoleAll":"-"}},
            {"LSHandlerURLScheme":"mailto","LSHandlerRoleAll":"com.apple.mail"}
        ]"#;
        assert_eq!(parse(Os::Macos, json).unwrap().key, "firefox");
        assert_eq!(
            parse(
                Os::Macos,
                r#"[{"LSHandlerURLScheme":"http","LSHandlerRoleAll":"com.Google.Chrome"}]"#
            )
            .unwrap()
            .key,
            "chrome"
        );
        assert_eq!(parse(Os::Macos, "[]").unwrap().key, "safari");
        assert_eq!(
            scan(Os::Macos, std::path::Path::new("/h"), |_, _| None)
                .unwrap()
                .key,
            "safari"
        );
        // A browser Slipstra doesn't know.
        assert!(parse(
            Os::Macos,
            r#"[{"LSHandlerURLScheme":"https","LSHandlerRoleAll":"com.example.web"}]"#
        )
        .is_none());
    }

    #[test]
    fn reads_windows_and_linux() {
        let out = "\r\nHKEY_CURRENT_USER\\...\\UserChoice\r\n    ProgId    REG_SZ    FirefoxURL-308046B0AF4A39CB\r\n";
        assert_eq!(parse(Os::Windows, out).unwrap().key, "firefox");
        assert_eq!(
            parse(Os::Windows, "    ProgId    REG_SZ    MSEdgeHTM")
                .unwrap()
                .key,
            "edge"
        );
        assert_eq!(
            parse(Os::Linux, "org.mozilla.firefox.desktop\n")
                .unwrap()
                .key,
            "firefox"
        );
        assert!(parse(Os::Linux, "epiphany.desktop").is_none());
        assert!(!find("safari").unwrap().on(Os::Linux));
    }

    #[test]
    fn finds_installed_desktop_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("org.mozilla.firefox.desktop"), "").unwrap();
        let dirs = vec![d.path().to_path_buf()];
        assert_eq!(
            linux_desktop_here(find("firefox").unwrap(), &dirs),
            Some("org.mozilla.firefox.desktop")
        );
        assert_eq!(linux_desktop_here(find("chrome").unwrap(), &dirs), None);
    }
}
