//! Scanners that read a machine's setup. Everything here is read-only.

pub mod apps;
pub mod browsers;
pub mod dev;
pub mod fonts;
pub mod look;
pub mod settings;
pub mod share;
pub mod steam;
mod vdf;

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
    pub look: look::Look,
    /// OS settings Slipstra can carry to another OS, and whether each is on here.
    pub settings: Vec<settings::SettingState>,
    pub dev: dev::DevSetup,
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
        look: look::scan(),
        settings: settings::scan(Os::current(), settings::run_here),
        dev: dev::scan(),
    }
}
