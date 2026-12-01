//! Scanners. Phase 0 ships the installed-apps scanner for each OS; the other categories
//! (extensions, browser profiles, Steam library, look, fonts, developer setup) land in Phase 1.

pub mod apps;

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
pub struct ScanReport {
    pub os: Os,
    pub apps: Vec<FoundApp>,
}

/// Run every available scanner for the current OS.
pub fn scan() -> ScanReport {
    let mut apps = apps::installed();
    apps.sort();
    apps.dedup_by(|a, b| a.name == b.name);
    ScanReport {
        os: Os::current(),
        apps,
    }
}
