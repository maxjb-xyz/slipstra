//! Scanners that read a machine's setup. Everything here is read-only.

pub mod apps;
pub mod browsers;
pub mod default_browser;
pub mod dev;
pub mod fonts;
pub mod look;
pub mod mac_wallpaper;
pub mod saves;
pub mod settings;
pub mod share;
pub mod steam;
mod vdf;
pub mod wifi;

use slipstra_core::Os;

/// An app found on this machine, before it is mapped to a catalog identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub struct FoundApp {
    pub name: String,
    pub version: Option<String>,
    /// Where it was found: a bundle path, a .desktop file, a registry key.
    pub source: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub os: Os,
    pub apps: Vec<FoundApp>,
    pub browsers: Vec<browsers::BrowserProfile>,
    pub steam: Option<steam::SteamLibrary>,
    pub fonts: Vec<fonts::Font>,
    /// Save folders of games in the game catalog.
    pub saves: Vec<saves::FoundSave>,
    pub look: look::Look,
    /// OS settings Slipstra can carry to another OS, and whether each is on here.
    pub settings: Vec<settings::SettingState>,
    pub dev: dev::DevSetup,
    /// The browser that opens links, by its key in [`default_browser::BROWSERS`].
    pub default_browser: Option<String>,
    /// Wi-Fi networks this computer remembers, by name only (passwords are read when one
    /// is picked).
    pub wifi: Vec<wifi::WifiNetwork>,
}

/// Run every scanner for the current OS. They run side by side: several wait on
/// commands (`defaults`, `npm ls -g`, `networksetup`), and one after another they took
/// seconds.
pub fn scan() -> ScanReport {
    std::thread::scope(|t| {
        let apps = t.spawn(|| {
            let mut apps = apps::installed();
            apps.sort();
            apps.dedup_by(|a, b| a.name == b.name);
            apps
        });
        let browsers = t.spawn(browsers::scan);
        let steam = t.spawn(steam::scan);
        let fonts = t.spawn(fonts::scan);
        let saves = t.spawn(|| {
            home()
                .map(|h| {
                    saves::scan(
                        &h,
                        Os::current(),
                        slipstra_catalog::games::builtin().values(),
                    )
                })
                .unwrap_or_default()
        });
        let look = t.spawn(look::scan);
        let settings = t.spawn(|| {
            let mut found = settings::scan(Os::current(), settings::run_here);
            // Touchpad settings only on a computer that has a touchpad, where that's known.
            if settings::has_touchpad() == Some(false) {
                found.retain(|s| {
                    settings::SETTINGS
                        .iter()
                        .any(|x| x.id == s.id && !x.touchpad)
                });
            }
            found
        });
        let dev = t.spawn(dev::scan);
        let default_browser = t.spawn(|| {
            home().and_then(|h| {
                default_browser::scan(Os::current(), &h, settings::run_here)
                    .map(|b| b.key.to_string())
            })
        });
        let wifi = t.spawn(|| wifi::scan(Os::current(), settings::run_here));
        // A scanner that panics leaves its part empty instead of failing the whole scan.
        ScanReport {
            os: Os::current(),
            apps: apps.join().unwrap_or_default(),
            browsers: browsers.join().unwrap_or_default(),
            steam: steam.join().unwrap_or_default(),
            fonts: fonts.join().unwrap_or_default(),
            saves: saves.join().unwrap_or_default(),
            look: look.join().unwrap_or_default(),
            settings: settings.join().unwrap_or_default(),
            dev: dev.join().unwrap_or_default(),
            default_browser: default_browser.join().unwrap_or_default(),
            wifi: wifi.join().unwrap_or_default(),
        }
    })
}

pub(crate) fn home() -> Option<std::path::PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from)
}
