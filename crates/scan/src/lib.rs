//! Scanners that read a machine's setup. Everything here is read-only.

pub mod apps;
pub mod browsers;
pub mod default_browser;
pub mod dev;
pub mod fonts;
pub mod look;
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

/// Run every scanner for the current OS.
pub fn scan() -> ScanReport {
    let mut apps = apps::installed();
    apps.sort();
    apps.dedup_by(|a, b| a.name == b.name);
    ScanReport {
        os: Os::current(),
        apps,
        browsers: browsers::scan(),
        steam: steam::scan(),
        fonts: fonts::scan(),
        saves: home()
            .map(|h| {
                saves::scan(
                    &h,
                    Os::current(),
                    slipstra_catalog::games::builtin().values(),
                )
            })
            .unwrap_or_default(),
        look: look::scan(),
        settings: {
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
        },
        dev: dev::scan(),
        default_browser: home().and_then(|h| {
            default_browser::scan(Os::current(), &h, settings::run_here).map(|b| b.key.to_string())
        }),
        wifi: wifi::scan(Os::current(), settings::run_here),
    }
}

pub(crate) fn home() -> Option<std::path::PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from)
}
