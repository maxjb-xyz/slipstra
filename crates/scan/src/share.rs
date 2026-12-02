//! "Share this computer's setup": turn a scan into the items Slipstra can sync.
//!
//! Only things another computer can actually apply become candidates:
//!
//! - apps that match the catalog and have a package Slipstra can install on this OS, scoped
//!   to this OS (`app:<catalog id>`);
//! - light or dark mode, everywhere (`look:dark-mode`);
//! - Chrome extensions from the Web Store, everywhere (`extension:chrome:<id>`);
//! - dotfiles found by the dev scan (`dev:<path>`): shell startup files per OS, the rest
//!   everywhere. Files that usually hold secrets (`.npmrc`) and folders aren't offered.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};
use slipstra_catalog::CatalogApp;
use slipstra_core::{Category, Hlc, Item, Os, Scope};

use crate::ScanReport;

/// One thing the person can choose to sync.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// The item to sync. Its version is a placeholder; the replica stamps it on edit.
    pub item: Item,
    /// What the person sees, e.g. "Visual Studio Code".
    pub label: String,
    /// "Look", "Apps", "Extensions" or "Dotfiles".
    pub group: String,
    /// Extra context, e.g. "Chrome" or "Dark".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Whether the synced profile already has this item. Filled in by the agent.
    pub synced: bool,
}

/// Whether Slipstra can install `app` on `os` without admin rights.
pub fn installable_on(app: &CatalogApp, os: Os) -> bool {
    let p = &app.packages;
    match os {
        Os::Windows => p.winget.is_some(),
        Os::Macos => p.brew_cask.is_some() || p.brew.is_some(),
        Os::Linux => p.flatpak.is_some(),
    }
}

fn item(id: String, category: Category, scope: Scope, value: Value) -> Item {
    let Value::Object(value) = value else {
        unreachable!("values are built as objects")
    };
    Item {
        id,
        category,
        scope,
        version: Hlc {
            millis: 0,
            counter: 0,
            node: "local".into(),
        },
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value,
    }
}

/// Everything from `report` that can be synced, grouped and sorted for display.
pub fn candidates(report: &ScanReport, catalog: &BTreeMap<String, CatalogApp>) -> Vec<Candidate> {
    let mut apps: BTreeMap<String, Candidate> = BTreeMap::new();
    for found in &report.apps {
        let Some(app) = slipstra_catalog::find_by_name(catalog, &found.name) else {
            continue;
        };
        if !installable_on(app, report.os) || apps.contains_key(&app.id) {
            continue;
        }
        apps.insert(
            app.id.clone(),
            Candidate {
                item: item(
                    format!("app:{}", app.id),
                    Category::App,
                    Scope::Os { os: report.os },
                    json!({}),
                ),
                label: app.name.clone(),
                group: "Apps".into(),
                detail: None,
                synced: false,
            },
        );
    }
    let mut apps: Vec<Candidate> = apps.into_values().collect();
    apps.sort_by_key(|c| c.label.to_lowercase());

    let mut extensions: BTreeMap<String, Candidate> = BTreeMap::new();
    for ext in report
        .browsers
        .iter()
        .filter(|b| b.browser == "Chrome")
        .flat_map(|b| &b.extensions)
    {
        if !is_extension_id(&ext.id) {
            continue;
        }
        extensions
            .entry(ext.id.clone())
            .or_insert_with(|| Candidate {
                item: item(
                    format!("extension:chrome:{}", ext.id),
                    Category::Extension,
                    Scope::Everywhere,
                    json!({ "browser": "chrome", "name": ext.name }),
                ),
                label: ext.name.clone(),
                group: "Extensions".into(),
                detail: Some("Chrome".into()),
                synced: false,
            });
    }
    let mut extensions: Vec<Candidate> = extensions.into_values().collect();
    extensions.sort_by_key(|c| c.label.to_lowercase());

    let mut out = Vec::new();
    if let Some(dark) = report.look.dark_mode {
        out.push(Candidate {
            item: item(
                "look:dark-mode".into(),
                Category::Look,
                Scope::Everywhere,
                json!({ "dark": dark }),
            ),
            label: "Light or dark mode".into(),
            group: "Look".into(),
            detail: Some(if dark { "Dark" } else { "Light" }.into()),
            synced: false,
        });
    }
    out.extend(apps);
    out.extend(extensions);
    if let Some(home) = home_dir() {
        out.extend(dotfiles(&home, &report.dev.dotfiles, report.os));
    }
    out
}

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(std::path::PathBuf::from)
}

/// Offered up to this size; the agent moves anything over 64 KB to R2 when it's shared.
pub const MAX_DOTFILE: u64 = 1024 * 1024;
const SECRET_DOTFILES: &[&str] = &[".npmrc"];
const SHELL_FILES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".zshrc",
    ".zprofile",
    ".profile",
];

/// Candidates for dotfiles at `rels` (paths relative to `home`).
pub fn dotfiles(home: &std::path::Path, rels: &[String], os: Os) -> Vec<Candidate> {
    use base64::Engine as _;
    let mut out = Vec::new();
    for rel in rels {
        if SECRET_DOTFILES.contains(&rel.as_str()) {
            continue;
        }
        let path = home.join(rel);
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_DOTFILE {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let rel = rel.replace('\\', "/");
        let shown = format!("~/{rel}");
        let value = match String::from_utf8(bytes) {
            Ok(text) => json!({ "path": shown, "content": text }),
            Err(e) => json!({
                "path": shown,
                "contentBase64": base64::engine::general_purpose::STANDARD.encode(e.into_bytes()),
            }),
        };
        let scope = if SHELL_FILES.contains(&rel.as_str()) {
            Scope::Os { os }
        } else {
            Scope::Everywhere
        };
        out.push(Candidate {
            item: item(format!("dev:{rel}"), Category::Dev, scope, value),
            label: shown,
            group: "Dotfiles".into(),
            detail: None,
            synced: false,
        });
    }
    out
}

/// Chrome extension ids are 32 letters from a to p.
pub fn is_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// Mark the candidates the synced profile already has (and hasn't deleted).
pub fn mark_synced(candidates: &mut [Candidate], synced: &[Item]) {
    for c in candidates {
        c.synced = synced
            .iter()
            .any(|i| !i.deleted && i.id == c.item.id && i.scope == c.item.scope);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browsers::{BrowserProfile, Extension};
    use crate::{dev::DevSetup, look::Look, FoundApp};

    fn found(name: &str) -> FoundApp {
        FoundApp {
            name: name.into(),
            version: None,
            source: String::new(),
        }
    }

    fn report(os: Os) -> ScanReport {
        let ublock = "cjpalhdlnbpafiamejdnhcphjbkeiagm";
        ScanReport {
            os,
            apps: vec![
                found("Visual Studio Code"),
                found("Code"),
                found("Python 3.12.1 (64-bit)"),
                found("Some Internal Tool"),
            ],
            browsers: vec![
                BrowserProfile {
                    browser: "Chrome".into(),
                    dir: "Default".into(),
                    name: "Me".into(),
                    extensions: vec![
                        Extension {
                            id: ublock.into(),
                            name: "uBlock Origin".into(),
                        },
                        Extension {
                            id: "not-an-id".into(),
                            name: "Broken".into(),
                        },
                    ],
                    bookmarks: None,
                },
                BrowserProfile {
                    browser: "Chrome".into(),
                    dir: "Profile 1".into(),
                    name: "Work".into(),
                    extensions: vec![Extension {
                        id: ublock.into(),
                        name: "uBlock Origin".into(),
                    }],
                    bookmarks: None,
                },
                BrowserProfile {
                    browser: "Edge".into(),
                    dir: "Default".into(),
                    name: "Edge".into(),
                    extensions: vec![Extension {
                        id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                        name: "Edge only".into(),
                    }],
                    bookmarks: None,
                },
            ],
            steam: None,
            fonts: vec![],
            look: Look {
                dark_mode: Some(true),
                wallpaper: None,
            },
            dev: DevSetup::default(),
        }
    }

    #[test]
    fn builds_candidates_from_a_scan() {
        let catalog = slipstra_catalog::builtin();
        let got = candidates(&report(Os::Windows), &catalog);
        let ids: Vec<&str> = got.iter().map(|c| c.item.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "look:dark-mode",
                "app:python",
                "app:vscode",
                "extension:chrome:cjpalhdlnbpafiamejdnhcphjbkeiagm"
            ]
        );
        assert_eq!(got[0].item.value["dark"], true);
        assert_eq!(got[0].item.scope, Scope::Everywhere);
        assert_eq!(got[2].item.scope, Scope::Os { os: Os::Windows });
        assert_eq!(got[3].item.category, Category::Extension);
    }

    #[test]
    fn skips_apps_without_a_package_for_this_os() {
        let mut catalog = slipstra_catalog::builtin();
        catalog.get_mut("vscode").unwrap().packages.flatpak = None;
        let got = candidates(&report(Os::Linux), &catalog);
        assert!(!got.iter().any(|c| c.item.id == "app:vscode"));
    }

    #[test]
    fn marks_synced_items() {
        let catalog = slipstra_catalog::builtin();
        let mut got = candidates(&report(Os::Windows), &catalog);
        let mut deleted = got[1].item.clone();
        deleted.deleted = true;
        let synced = [got[0].item.clone(), deleted];
        mark_synced(&mut got, &synced);
        assert!(got[0].synced);
        assert!(!got[1].synced);
    }

    #[test]
    fn offers_dotfiles_but_not_secrets_or_folders() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        std::fs::write(h.join(".gitconfig"), "[user]\n").unwrap();
        std::fs::write(h.join(".zshrc"), "export A=1\n").unwrap();
        std::fs::write(h.join(".npmrc"), "//registry/:_authToken=x\n").unwrap();
        std::fs::create_dir_all(h.join(".config/nvim")).unwrap();
        std::fs::write(h.join(".vimrc"), [0xffu8, 0]).unwrap();
        let rels: Vec<String> = [".gitconfig", ".zshrc", ".npmrc", ".config/nvim", ".vimrc"]
            .map(String::from)
            .to_vec();
        let got = dotfiles(h, &rels, Os::Macos);
        let ids: Vec<&str> = got.iter().map(|c| c.item.id.as_str()).collect();
        assert_eq!(ids, ["dev:.gitconfig", "dev:.zshrc", "dev:.vimrc"]);
        assert_eq!(got[0].item.scope, Scope::Everywhere);
        assert_eq!(got[0].item.value["path"], "~/.gitconfig");
        assert_eq!(got[0].item.value["content"], "[user]\n");
        assert_eq!(got[1].item.scope, Scope::Os { os: Os::Macos });
        assert_eq!(got[2].item.value["contentBase64"], "/wA=");
    }

    #[test]
    fn extension_ids() {
        assert!(is_extension_id("cjpalhdlnbpafiamejdnhcphjbkeiagm"));
        assert!(!is_extension_id("cjpalhdlnbpafiamejdnhcphjbkeiagz"));
        assert!(!is_extension_id("short"));
    }
}
