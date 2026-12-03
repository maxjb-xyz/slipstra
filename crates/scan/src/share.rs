//! "Share this computer's setup": turn a scan into the items Slipstra can sync.
//!
//! Only things another computer can actually apply become candidates:
//!
//! - apps that match the catalog and have a package Slipstra can install on this OS,
//!   everywhere unless no other OS can have them (`app:<catalog id>`). Another OS installs the same app, or the catalog's
//!   alternative where the app doesn't run (CotEditor on a Mac for Notepad++);
//! - settings files of those apps that the catalog knows, everywhere unless only this OS
//!   has them (`app_config:<app>:<file>`), e.g. VS Code's `settings.json`;
//! - light or dark mode, the wallpaper, the accent color and the idle time before the
//!   screen locks, everywhere (`look:dark-mode`, `look:wallpaper`, `look:accent-color`,
//!   `look:idle-lock`);
//! - OS settings that mean the same everywhere, like showing file extensions
//!   (`setting:<id>`, see [`crate::settings`]);
//! - Chrome extensions from the Web Store, everywhere (`extension:chrome:<id>`);
//! - command-line tools on PATH that the catalog knows (`app:<id>`), and packages from
//!   `cargo install` and `npm install -g` (`tool:<manager>:<name>`), everywhere;
//! - SSH keys, only one by one (`ssh_key:<name>`, marked `sensitive`);
//! - dotfiles found by the dev scan (`dev:<path>`): shell startup files per OS, the rest
//!   everywhere. Files that usually hold secrets (`.npmrc`) and folders aren't offered;
//! - Steam games, everywhere (`steam:<app id>`), installed through Steam on other computers;
//! - save folders of games in the game catalog, up to 8 MB, everywhere
//!   (`game_save:<game>`);
//! - bookmarks of Chrome, Edge and Brave's main profile, everywhere (`bookmarks:<browser>`);
//! - fonts the person installed, everywhere (`font:<file>`);
//! - the default browser, everywhere (`browser:default`, see [`crate::default_browser`]);
//! - saved Wi-Fi networks, everywhere, only one by one (`wifi:<name>`, marked `sensitive`;
//!   the password is read when one is picked, see [`crate::wifi`]);
//! - touchpad speed, only to computers on the same OS (`setting:touchpad-speed`).
//!
//! Bookmarks, fonts and the wallpaper carry `localPath` instead of their content: the agent reads the file
//! only when it's picked.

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
    /// Never picked by "everything": SSH keys are synced only one by one, by choice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sensitive: bool,
    /// For apps: each OS Slipstra can install it on, or the app it installs there instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs_on: Vec<RunsOn>,
}

/// One OS an app can go to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunsOn {
    pub os: Os,
    /// The catalog app installed there instead (CotEditor on macOS for Notepad++).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instead: Option<String>,
}

/// Where a catalog app can be installed, by OS, with the alternative where it can't.
pub fn runs_on(app: &CatalogApp, catalog: &BTreeMap<String, CatalogApp>) -> Vec<RunsOn> {
    OSES.iter()
        .filter_map(|&os| {
            if app.installable_on(os) {
                return Some(RunsOn { os, instead: None });
            }
            let alt = app.alternatives.get(os)?;
            let name = catalog
                .get(alt)
                .map_or_else(|| alt.clone(), |a| a.name.clone());
            Some(RunsOn {
                os,
                instead: Some(name),
            })
        })
        .collect()
}

const OSES: [Os; 3] = [Os::Windows, Os::Macos, Os::Linux];

/// Everywhere when another OS can install the app or its alternative; otherwise just this
/// OS, so other computers don't list a step that can never happen.
fn app_scope(app: &CatalogApp, os: Os) -> Scope {
    let elsewhere = OSES
        .iter()
        .any(|o| *o != os && (app.installable_on(*o) || app.alternatives.get(*o).is_some()));
    if elsewhere {
        Scope::Everywhere
    } else {
        Scope::Os { os }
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

/// The catalog app an installed app is: by the `.app` bundle a Homebrew cask installs, by
/// the Flatpak id its launcher is named after, and otherwise by name.
pub fn find_installed<'a>(
    catalog: &'a BTreeMap<String, CatalogApp>,
    found: &crate::FoundApp,
) -> Option<&'a CatalogApp> {
    let file = std::path::Path::new(&found.source)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let exact = if file.ends_with(".app") {
        slipstra_catalog::find_by_bundle(catalog, &file)
    } else if let Some(id) = file.strip_suffix(".desktop") {
        slipstra_catalog::find_by_flatpak(catalog, id)
    } else {
        None
    };
    exact.or_else(|| slipstra_catalog::find_by_name(catalog, &found.name))
}

/// Everything from `report` that can be synced, grouped and sorted for display.
pub fn candidates(report: &ScanReport, catalog: &BTreeMap<String, CatalogApp>) -> Vec<Candidate> {
    let mut apps: BTreeMap<String, Candidate> = BTreeMap::new();
    let mut found_apps: BTreeMap<&str, &CatalogApp> = BTreeMap::new();
    for found in &report.apps {
        let Some(app) = find_installed(catalog, found) else {
            continue;
        };
        found_apps.insert(&app.id, app);
        if !app.installable_on(report.os) || apps.contains_key(&app.id) {
            continue;
        }
        apps.insert(
            app.id.clone(),
            Candidate {
                item: item(
                    format!("app:{}", app.id),
                    Category::App,
                    app_scope(app, report.os),
                    json!({}),
                ),
                label: app.name.clone(),
                group: "Apps".into(),
                detail: None,
                synced: false,
                sensitive: false,
                runs_on: vec![],
            },
        );
    }
    // Command-line tools on PATH that the catalog knows, unless already offered as apps.
    let mut tools: BTreeMap<String, Candidate> = BTreeMap::new();
    for command in &report.dev.tools {
        let Some(app) = slipstra_catalog::find_by_command(catalog, command) else {
            continue;
        };
        if !app.installable_on(report.os) || apps.contains_key(&app.id) {
            continue;
        }
        found_apps.insert(&app.id, app);
        tools.entry(app.id.clone()).or_insert_with(|| Candidate {
            item: item(
                format!("app:{}", app.id),
                Category::App,
                app_scope(app, report.os),
                json!({}),
            ),
            label: app.name.clone(),
            group: "Developer tools".into(),
            detail: Some(command.clone()),
            synced: false,
            sensitive: false,
            runs_on: vec![],
        });
    }
    let mut apps: Vec<Candidate> = apps.into_values().collect();
    apps.sort_by_key(|c| c.label.to_lowercase());
    let mut tools: Vec<Candidate> = tools.into_values().collect();
    tools.sort_by_key(|c| c.label.to_lowercase());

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
                sensitive: false,
                runs_on: vec![],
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
            sensitive: false,
            runs_on: vec![],
        });
    }
    out.extend(look(&report.look, report.os));
    out.extend(fonts(report));
    let home = crate::home();
    let found: Vec<&CatalogApp> = found_apps.into_values().collect();
    let configs = home
        .as_deref()
        .map(|h| app_configs(h, report.os, &found))
        .unwrap_or_default();
    out.extend(settings(report));
    out.extend(wifi(report));
    out.extend(default_browser(report));
    out.extend(apps);
    out.extend(tools);
    out.extend(globals(report));
    out.extend(configs.iter().cloned());
    out.extend(extensions);
    out.extend(games(report));
    out.extend(saves(report));
    out.extend(bookmarks(report, crate::browsers::chromium_dir));
    if let Some(home) = home {
        out.extend(ssh_keys(&home, &report.dev.ssh_keys));
        // A dotfile an app's settings already cover (`.wezterm.lua`) is offered once.
        let covered: Vec<&Value> = configs.iter().map(|c| &c.item.value["localPath"]).collect();
        out.extend(
            dotfiles(&home, &report.dev.dotfiles, report.os)
                .into_iter()
                .filter(|d| {
                    let rel = d.item.id.trim_start_matches("dev:");
                    let local = Value::String(home.join(rel).to_string_lossy().into_owned());
                    !covered.contains(&&local)
                }),
        );
    }
    for c in &mut out {
        if let Some(app) = c
            .item
            .id
            .strip_prefix("app:")
            .and_then(|id| catalog.get(id))
        {
            c.runs_on = runs_on(app, catalog);
        }
    }
    out
}

/// Game saves, everywhere (`game_save:<game>`). Folders over 8 MB don't sync yet.
pub fn saves(report: &ScanReport) -> Vec<Candidate> {
    report
        .saves
        .iter()
        .filter(|s| s.size_bytes <= MAX_SAVES)
        .map(|s| Candidate {
            item: item(
                format!("game_save:{}", s.game),
                Category::GameSave,
                Scope::Everywhere,
                json!({ "game": s.game, "localDir": s.path }),
            ),
            label: format!("{} saves", s.name),
            group: "Game saves".into(),
            detail: Some(format_size(s.size_bytes)),
            synced: false,
            sensitive: false,
            runs_on: vec![],
        })
        .collect()
}

const MAX_SAVES: u64 = 8 * 1024 * 1024;

/// Packages from `cargo install` and `npm install -g`, everywhere (`tool:<manager>:<name>`).
pub fn globals(report: &ScanReport) -> Vec<Candidate> {
    report
        .dev
        .globals
        .iter()
        .map(|g| Candidate {
            item: item(
                format!("tool:{}:{}", g.manager, g.name),
                Category::Dev,
                Scope::Everywhere,
                json!({ "manager": g.manager, "name": g.name }),
            ),
            label: g.name.clone(),
            group: "Developer tools".into(),
            detail: Some(g.manager.clone()),
            synced: false,
            sensitive: false,
            runs_on: vec![],
        })
        .collect()
}

/// SSH keys, everywhere (`ssh_key:<name>`). Only offered, never picked for the person: the
/// private key is read when it's picked, and travels end-to-end encrypted like everything.
pub fn ssh_keys(home: &std::path::Path, names: &[String]) -> Vec<Candidate> {
    let dir = home.join(".ssh");
    names
        .iter()
        .filter_map(|name| {
            let public = std::fs::read_to_string(dir.join(format!("{name}.pub"))).ok()?;
            Some(Candidate {
                item: item(
                    format!("ssh_key:{name}"),
                    Category::Dev,
                    Scope::Everywhere,
                    json!({
                        "name": name,
                        "public": public,
                        "localPath": dir.join(name).to_string_lossy(),
                    }),
                ),
                label: name.clone(),
                group: "SSH keys".into(),
                detail: public.split_whitespace().nth(2).map(str::to_string),
                synced: false,
                sensitive: true,
                runs_on: vec![],
            })
        })
        .collect()
}

/// OS settings, like showing file extensions, everywhere (`setting:<id>`).
pub fn settings(report: &ScanReport) -> Vec<Candidate> {
    report
        .settings
        .iter()
        .filter_map(|s| {
            let setting = crate::settings::SETTINGS.iter().find(|x| x.id == s.id)?;
            if setting.number {
                // Numbers mean different things on each OS, so only the same OS gets them.
                let value = s.value.clone()?;
                return Some(Candidate {
                    item: item(
                        setting.item_id(),
                        Category::Setting,
                        Scope::Os { os: report.os },
                        json!({ "value": value }),
                    ),
                    label: setting.label.into(),
                    group: "Settings".into(),
                    detail: Some(format!("{} only", os_name(report.os))),
                    synced: false,
                    sensitive: false,
                    runs_on: vec![],
                });
            }
            Some(Candidate {
                item: item(
                    setting.item_id(),
                    Category::Setting,
                    Scope::Everywhere,
                    json!({ "on": s.on }),
                ),
                label: setting.label.into(),
                group: "Settings".into(),
                detail: Some(if s.on { "On" } else { "Off" }.into()),
                synced: false,
                sensitive: false,
                runs_on: vec![],
            })
        })
        .collect()
}

fn os_name(os: Os) -> &'static str {
    match os {
        Os::Windows => "Windows",
        Os::Macos => "Mac",
        Os::Linux => "Linux",
    }
}

/// Wi-Fi networks, everywhere (`wifi:<name>`). Off until the person turns each one on: the
/// password is read then, by the agent, never as part of a scan.
pub fn wifi(report: &ScanReport) -> Vec<Candidate> {
    report
        .wifi
        .iter()
        .map(|n| Candidate {
            item: item(
                format!("{}{}", crate::wifi::PREFIX, n.name),
                Category::Wifi,
                Scope::Everywhere,
                json!({ "name": n.name }),
            ),
            label: n.name.clone(),
            group: "Wi-Fi".into(),
            detail: None,
            synced: false,
            sensitive: true,
            runs_on: vec![],
        })
        .collect()
}

/// The browser that opens links, everywhere (`browser:default`).
pub fn default_browser(report: &ScanReport) -> Vec<Candidate> {
    let Some(b) = report
        .default_browser
        .as_deref()
        .and_then(crate::default_browser::find)
    else {
        return vec![];
    };
    vec![Candidate {
        item: item(
            crate::default_browser::ITEM_ID.into(),
            Category::Setting,
            Scope::Everywhere,
            json!({ "browser": b.key }),
        ),
        label: "Default browser".into(),
        group: "Default browser".into(),
        detail: Some(b.name.into()),
        synced: false,
        sensitive: false,
        runs_on: vec![],
    }]
}

/// Settings files of `apps` that exist here and that the catalog knows how to carry to
/// another OS.
pub fn app_configs(home: &std::path::Path, os: Os, apps: &[&CatalogApp]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for app in apps {
        for config in &app.configs {
            let Some(paths) = config.paths.get(os) else {
                continue;
            };
            let Some(path) = paths.all().into_iter().map(|rel| home.join(rel)).find(|p| {
                std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_DOTFILE)
            }) else {
                continue;
            };
            let only_here = OSES
                .iter()
                .all(|o| *o == os || config.paths.get(*o).is_none());
            out.push(Candidate {
                item: item(
                    format!("app_config:{}:{}", app.id, config.file),
                    Category::AppConfig,
                    if only_here {
                        Scope::Os { os }
                    } else {
                        Scope::Everywhere
                    },
                    json!({
                        "app": app.id,
                        "file": config.file,
                        "localPath": path.to_string_lossy(),
                    }),
                ),
                label: format!("{} {}", app.name, config.file),
                group: "App settings".into(),
                detail: None,
                synced: false,
                sensitive: false,
                runs_on: vec![],
            });
        }
    }
    out
}

/// Steam games installed here.
pub fn games(report: &ScanReport) -> Vec<Candidate> {
    let Some(steam) = &report.steam else {
        return vec![];
    };
    steam
        .games
        .iter()
        .map(|g| Candidate {
            item: item(
                format!("steam:{}", g.app_id),
                Category::App,
                Scope::Everywhere,
                json!({ "appId": g.app_id, "name": g.name }),
            ),
            label: g.name.clone(),
            group: "Games".into(),
            detail: (g.size_bytes > 0).then(|| format_size(g.size_bytes)),
            synced: false,
            sensitive: false,
            runs_on: vec![],
        })
        .collect()
}

/// "12.4 GB", "800 MB".
pub fn format_size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else if bytes >= 1_000_000 {
        format!("{} MB", (bytes as f64 / 1e6).ceil() as u64)
    } else {
        format!("{} KB", (bytes as f64 / 1e3).ceil().max(1.0) as u64)
    }
}

/// Bookmarks of each Chromium browser's main profile. `dir_of` finds a browser's data folder.
pub fn bookmarks(
    report: &ScanReport,
    dir_of: impl Fn(&str) -> Option<std::path::PathBuf>,
) -> Vec<Candidate> {
    const BROWSERS: &[(&str, &str)] = &[("Chrome", "chrome"), ("Edge", "edge"), ("Brave", "brave")];
    let mut out = Vec::new();
    for (name, id) in BROWSERS {
        let Some(count) = report
            .browsers
            .iter()
            .find(|p| p.browser == *name && p.dir == "Default")
            .and_then(|p| p.bookmarks)
            .filter(|n| *n > 0)
        else {
            continue;
        };
        let Some(path) = dir_of(name).map(|d| d.join("Default").join("Bookmarks")) else {
            continue;
        };
        out.push(Candidate {
            item: item(
                format!("bookmarks:{id}"),
                Category::AppConfig,
                Scope::Everywhere,
                json!({ "browser": id, "localPath": path.to_string_lossy() }),
            ),
            label: format!("{name} bookmarks"),
            group: "Bookmarks".into(),
            detail: Some(format!("{count} bookmarks")),
            synced: false,
            sensitive: false,
            runs_on: vec![],
        });
    }
    out
}

/// The wallpaper (a picture up to 8 MB, carried as a file, and on a Mac the exact choice,
/// moving or Dynamic Desktop ones included), the accent color and the idle time before the
/// screen locks, everywhere; the screen saver, to computers with the same OS.
pub fn look(look: &crate::look::Look, os: Os) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut push = |id: &str, scope: Scope, value: Value, label: &str, detail: String| {
        out.push(Candidate {
            item: item(id.into(), Category::Look, scope, value),
            label: label.into(),
            group: "Look".into(),
            detail: Some(detail),
            synced: false,
            sensitive: false,
            runs_on: vec![],
        })
    };
    let still = look
        .wallpaper
        .as_ref()
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= 8 * 1024 * 1024));
    if still.is_some() || look.mac_wallpaper.is_some() {
        let mut value = serde_json::Map::new();
        let mut detail = look.wallpaper_name.clone();
        if let Some(path) = still {
            let mut head = [0u8; 16];
            let n = std::fs::File::open(path)
                .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
                .unwrap_or(0);
            // A still made from a Mac wallpaper is named after it, not the cache file.
            let file = match (&look.mac_wallpaper, &look.wallpaper_name) {
                (Some(_), Some(name)) => format!("{}.jpg", file_safe(name)),
                _ => crate::look::wallpaper_file_name(path, &head[..n]),
            };
            detail.get_or_insert_with(|| file.clone());
            value.insert("file".into(), file.into());
            value.insert("localPath".into(), path.clone().into());
        }
        if let Some(mac) = &look.mac_wallpaper {
            value.insert("mac".into(), serde_json::to_value(mac).unwrap_or_default());
            if let Some(name) = &look.wallpaper_name {
                value.insert("name".into(), name.clone().into());
            }
            if still.is_some() {
                detail = detail.map(|d| format!("{d} · a still picture on Windows and Linux"));
            }
        }
        // Without a still picture, only another Mac can show it.
        let scope = if still.is_some() {
            Scope::Everywhere
        } else {
            Scope::Os { os: Os::Macos }
        };
        push(
            "look:wallpaper",
            scope,
            Value::Object(value),
            "Wallpaper",
            detail.unwrap_or_else(|| "Wallpaper".into()),
        );
    }
    if let Some(saver) = &look.screensaver {
        push(
            "look:screensaver",
            Scope::Os { os },
            serde_json::to_value(saver).unwrap_or_default(),
            "Screen saver",
            format!("{} · {} only", saver.name, os_name(os)),
        );
    }
    if let Some(accent) = &look.accent {
        let mut shown = accent.clone();
        shown[..1].make_ascii_uppercase();
        push(
            "look:accent-color",
            Scope::Everywhere,
            json!({ "accent": accent }),
            "Accent color",
            shown,
        );
    }
    if let Some(minutes) = look.idle_minutes {
        push(
            "look:idle-lock",
            Scope::Everywhere,
            json!({ "minutes": minutes }),
            "Lock the screen after",
            if minutes == 0 {
                "Never".into()
            } else {
                format!("{minutes} min")
            },
        );
    }
    out
}

/// A name that's safe as a file name everywhere.
fn file_safe(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                ' '
            }
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        "Wallpaper".into()
    } else {
        cleaned
    }
}

/// A folder the person picked to sync (`folder:~/Documents/Notes`). It must be inside the
/// home folder, so it lands at the same place on every computer.
pub fn folder(path: &std::path::Path, home: &std::path::Path) -> Result<Candidate, String> {
    let rel = path
        .strip_prefix(home)
        .map_err(|_| "pick a folder inside your home folder".to_string())?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.is_empty() {
        return Err("pick a folder inside your home folder, not the whole home folder".into());
    }
    if parts.iter().any(|p| p.starts_with('.')) {
        return Err("hidden folders can't be synced".into());
    }
    let shown = format!("~/{}", parts.join("/"));
    Ok(Candidate {
        item: item(
            format!("folder:{shown}"),
            Category::File,
            Scope::Everywhere,
            json!({ "path": shown, "folderPath": path.to_string_lossy() }),
        ),
        label: parts.last().cloned().unwrap_or_default(),
        group: "Folders".into(),
        detail: Some(shown),
        synced: false,
        sensitive: false,
        runs_on: vec![],
    })
}

/// Fonts that can be installed per user elsewhere.
pub fn fonts(report: &ScanReport) -> Vec<Candidate> {
    const EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc"];
    let mut seen = std::collections::BTreeSet::new();
    report
        .fonts
        .iter()
        .filter(|f| f.size_bytes <= 8 * 1024 * 1024 && !f.file.starts_with('.'))
        .filter(|f| {
            std::path::Path::new(&f.file)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        })
        .filter(|f| seen.insert(f.file.clone()))
        .map(|f| Candidate {
            item: item(
                format!("font:{}", f.file),
                Category::Font,
                Scope::Everywhere,
                json!({ "file": f.file, "localPath": f.path }),
            ),
            label: f.file.clone(),
            group: "Fonts".into(),
            detail: None,
            synced: false,
            sensitive: false,
            runs_on: vec![],
        })
        .collect()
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
            Ok(text) => match slipstra_core::template::make(&text, &home.to_string_lossy()) {
                Some(t) => json!({ "path": shown, "content": t, "template": true }),
                None => json!({ "path": shown, "content": text }),
            },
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
            sensitive: false,
            runs_on: vec![],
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

    fn generated(id: &str, name: &str, yaml_packages: &str, bundle: &str) -> CatalogApp {
        let mut app = slipstra_catalog::parse(
            &format!("{id}.yaml"),
            &format!("id: {id}\nname: {name}\npackages:\n{yaml_packages}"),
        )
        .unwrap();
        app.generated = true;
        if !bundle.is_empty() {
            app.bundles = vec![bundle.into()];
        }
        app
    }

    #[test]
    fn finds_generated_apps_by_bundle_flatpak_id_and_unique_name() {
        let mut catalog = slipstra_catalog::builtin();
        for app in [
            generated(
                "lens",
                "Lens",
                "  brew_cask: lens\n  flatpak: dev.k8slens.OpenLens\n",
                "Lens.app",
            ),
            generated("notes-a", "Notes", "  winget: A.Notes\n", ""),
            generated("notes-b", "Notes", "  winget: B.Notes\n", ""),
        ] {
            catalog.insert(app.id.clone(), app);
        }
        let at = |name: &str, source: &str| {
            let f = FoundApp {
                name: name.into(),
                version: None,
                source: source.into(),
            };
            find_installed(&catalog, &f).map(|a| a.id.clone())
        };
        assert_eq!(
            at("Whatever", "/Applications/Lens.app").as_deref(),
            Some("lens")
        );
        assert_eq!(
            at(
                "OpenLens",
                "/var/lib/flatpak/exports/share/applications/dev.k8slens.OpenLens.desktop"
            )
            .as_deref(),
            Some("lens")
        );
        assert_eq!(at("Lens", r"HKLM\Software\X").as_deref(), Some("lens"));
        // Two generated apps called Notes: neither is guessed.
        assert_eq!(at("Notes", ""), None);
        // Hand-written apps still match by name first.
        assert_eq!(at("Visual Studio Code", "").as_deref(), Some("vscode"));
    }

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
            settings: vec![],
            saves: vec![],
            look: Look {
                dark_mode: Some(true),
                wallpaper: None,
                accent: Some("purple".into()),
                idle_minutes: Some(5),
                ..Default::default()
            },
            dev: DevSetup::default(),
            default_browser: None,
            wifi: vec![],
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
                "look:accent-color",
                "look:idle-lock",
                "app:python",
                "app:vscode",
                "extension:chrome:cjpalhdlnbpafiamejdnhcphjbkeiagm"
            ]
        );
        assert_eq!(got[0].item.value["dark"], true);
        assert_eq!(got[0].item.scope, Scope::Everywhere);
        assert_eq!(got[1].detail.as_deref(), Some("Purple"));
        let vscode = got.iter().find(|c| c.item.id == "app:vscode").unwrap();
        assert_eq!(vscode.runs_on.len(), 3);
        assert!(vscode.runs_on.iter().all(|r| r.instead.is_none()));
        assert_eq!(got[2].item.value["minutes"], 5);
        assert_eq!(got[4].item.scope, Scope::Everywhere);
        assert_eq!(got[5].item.category, Category::Extension);
    }

    #[test]
    fn offers_command_line_tools_the_catalog_knows() {
        let catalog = slipstra_catalog::builtin();
        let mut r = report(Os::Macos);
        r.dev.tools = ["rg", "code", "made-up-tool"].map(String::from).to_vec();
        let got = candidates(&r, &catalog);
        let tools: Vec<&str> = got
            .iter()
            .filter(|c| c.group == "Developer tools")
            .map(|c| c.item.id.as_str())
            .collect();
        // VS Code is already offered under Apps.
        assert_eq!(tools, ["app:ripgrep"]);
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
    fn offers_app_settings_the_catalog_knows() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let catalog = slipstra_catalog::builtin();
        let dir = h.join(".var/app/com.visualstudio.code/config/Code/User");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), "{}").unwrap();
        let got = app_configs(h, Os::Linux, &[&catalog["vscode"]]);
        assert_eq!(got.len(), 1, "keybindings.json isn't there");
        assert_eq!(got[0].item.id, "app_config:vscode:settings.json");
        assert_eq!(got[0].item.category, Category::AppConfig);
        assert_eq!(got[0].item.value["app"], "vscode");
        assert_eq!(
            got[0].item.value["localPath"],
            h.join(".var/app/com.visualstudio.code/config/Code/User/settings.json")
                .to_string_lossy()
                .as_ref()
        );
        assert!(app_configs(h, Os::Macos, &[&catalog["vscode"]]).is_empty());
    }

    #[test]
    fn wifi_default_browser_and_touchpad_speed() {
        let mut r = report(Os::Linux);
        r.wifi = vec![crate::wifi::WifiNetwork {
            name: "Home".into(),
        }];
        r.default_browser = Some("firefox".into());
        r.settings = vec![
            crate::settings::SettingState {
                id: "touchpad-speed".into(),
                on: true,
                value: Some("0.25".into()),
            },
            crate::settings::SettingState {
                id: "tap-to-click".into(),
                on: true,
                value: None,
            },
        ];
        let got = candidates(&r, &slipstra_catalog::builtin());
        let find = |id: &str| got.iter().find(|c| c.item.id == id).unwrap();
        let wifi = find("wifi:Home");
        assert!(wifi.sensitive);
        assert_eq!(wifi.item.category, Category::Wifi);
        assert!(wifi.item.value.get("password").is_none());
        let browser = find("browser:default");
        assert_eq!(browser.item.value["browser"], "firefox");
        assert_eq!(browser.detail.as_deref(), Some("Firefox"));
        let speed = find("setting:touchpad-speed");
        assert_eq!(speed.item.scope, Scope::Os { os: Os::Linux });
        assert_eq!(speed.item.value["value"], "0.25");
        let tap = find("setting:tap-to-click");
        assert_eq!(tap.item.scope, Scope::Everywhere);
        assert_eq!(tap.item.value["on"], true);
    }

    #[test]
    fn extension_ids() {
        assert!(is_extension_id("cjpalhdlnbpafiamejdnhcphjbkeiagm"));
        assert!(!is_extension_id("cjpalhdlnbpafiamejdnhcphjbkeiagz"));
        assert!(!is_extension_id("short"));
    }

    #[test]
    fn games_bookmarks_and_fonts() {
        use crate::fonts::Font;
        use crate::steam::{SteamGame, SteamLibrary};
        let mut r = report(Os::Linux);
        r.steam = Some(SteamLibrary {
            root: "/steam".into(),
            games: vec![SteamGame {
                app_id: 570,
                name: "Dota 2".into(),
                size_bytes: 42_000_000_000,
            }],
        });
        r.browsers[0].bookmarks = Some(12);
        r.browsers[2].bookmarks = Some(0);
        r.fonts = vec![
            Font {
                file: "Inter.ttf".into(),
                path: "/home/me/.local/share/fonts/Inter.ttf".into(),
                size_bytes: 300_000,
            },
            Font {
                file: "Web.woff2".into(),
                path: "/x/Web.woff2".into(),
                size_bytes: 1,
            },
        ];
        let g = games(&r);
        assert_eq!(g[0].item.id, "steam:570");
        assert_eq!(g[0].detail.as_deref(), Some("42.0 GB"));

        let b = bookmarks(&r, |name| {
            Some(std::path::PathBuf::from(format!("/data/{name}")))
        });
        assert_eq!(
            b.len(),
            1,
            "Edge has no bookmarks and Profile 1 isn't the main one"
        );
        assert_eq!(b[0].item.id, "bookmarks:chrome");
        assert_eq!(
            b[0].item.value["localPath"],
            std::path::Path::new("/data/Chrome")
                .join("Default")
                .join("Bookmarks")
                .to_string_lossy()
                .as_ref()
        );
        assert_eq!(b[0].detail.as_deref(), Some("12 bookmarks"));

        let f = fonts(&r);
        assert_eq!(f.len(), 1, "web fonts aren't installable");
        assert_eq!(f[0].item.id, "font:Inter.ttf");
        assert_eq!(f[0].item.category, Category::Font);
    }

    #[test]
    fn apps_say_where_they_run() {
        let catalog = slipstra_catalog::builtin();
        let npp = &catalog["notepad-plus-plus"];
        let got = runs_on(npp, &catalog);
        assert_eq!(
            got[0],
            RunsOn {
                os: Os::Windows,
                instead: None
            }
        );
        assert!(got
            .iter()
            .any(|r| r.os == Os::Macos && r.instead.as_deref() == Some("CotEditor")));
    }

    #[test]
    fn folders_must_be_inside_home() {
        let home = std::path::Path::new("/home/max");
        let c = folder(std::path::Path::new("/home/max/Documents/Notes"), home).unwrap();
        assert_eq!(c.item.id, "folder:~/Documents/Notes");
        assert_eq!(c.label, "Notes");
        assert_eq!(c.item.value["path"], "~/Documents/Notes");
        assert!(folder(std::path::Path::new("/etc"), home).is_err());
        assert!(folder(home, home).is_err());
        assert!(folder(std::path::Path::new("/home/max/.ssh"), home).is_err());
    }
}
