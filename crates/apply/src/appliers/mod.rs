//! The appliers that ship with the agent.

pub mod app_config;
pub mod bookmarks;
pub mod default_browser;
pub mod desktop;
pub mod dev_tool;
pub mod extension;
pub mod file;
pub mod folder;
pub mod font;
pub mod game_save;
pub mod look;
pub mod package;
pub mod settings;
pub mod ssh_key;
pub mod steam;
pub mod update;
pub mod wifi;

use std::collections::BTreeMap;
use std::sync::Arc;

use slipstra_catalog::CatalogApp;
use slipstra_core::Os;

use crate::shell::Shell;
use crate::Applier;

/// Every built-in applier for `os`, with this computer's data folder.
pub fn builtin(
    os: Os,
    shell: Arc<dyn Shell>,
    catalog: BTreeMap<String, CatalogApp>,
    data_dir: &std::path::Path,
) -> Vec<Box<dyn Applier>> {
    let chunks = crate::chunk_dir(data_dir);
    let files = || file::FileApplier::new(crate::paths::home()).with_chunks(chunks.clone());
    // The agent's own binary runs the elevated `helper` subcommand.
    let helper = std::env::current_exe().ok().filter(|p| {
        p.file_stem()
            .is_some_and(|s| s.to_string_lossy().starts_with("slipstra-agent"))
    });
    vec![
        Box::new(app_config::AppConfigs::new(os, catalog.clone(), files())),
        Box::new(dev_tool::DevTools::new(os, shell.clone())),
        Box::new(ssh_key::SshKeys::new(files())),
        Box::new(folder::Folders::new(
            files(),
            chunks
                .parent()
                .and_then(|p| p.parent())
                .map(|d| d.join("folders")),
        )),
        Box::new(files()),
        Box::new(font::Fonts::new(os, shell.clone(), files())),
        Box::new(bookmarks::Bookmarks::new(os, shell.clone(), files())),
        Box::new(game_save::GameSaves::new(
            os,
            shell.clone(),
            slipstra_catalog::games::builtin(),
            crate::paths::home(),
            files(),
        )),
        Box::new(steam::SteamGames::new(
            os,
            shell.clone(),
            slipstra_scan::steam::candidate_roots(),
        )),
        Box::new(update::Updates::new(os, shell.clone(), catalog.clone())),
        Box::new(look::DarkMode::new(os, shell.clone())),
        Box::new(desktop::Wallpaper::new(os, shell.clone(), files())),
        Box::new(desktop::AccentColor::new(os, shell.clone())),
        Box::new(desktop::IdleLock::new(os, shell.clone())),
        Box::new(settings::Settings::new(os, shell.clone())),
        Box::new(default_browser::DefaultBrowser::new(
            os,
            shell.clone(),
            crate::paths::home().unwrap_or_default(),
        )),
        Box::new(wifi::Wifi::new(os, shell.clone())),
        Box::new(
            extension::ChromeExtensions::new(os, shell.clone(), crate::paths::home())
                .with_helper(helper.clone()),
        ),
        Box::new(
            package::Packages::new(os, shell, catalog)
                .with_helper(helper)
                .with_data_dir(Some(data_dir.to_path_buf()))
                .with_home(crate::paths::home()),
        ),
    ]
}

/// A string field of an item's value.
pub(crate) fn str_field<'a>(item: &'a slipstra_core::Item, key: &str) -> Option<&'a str> {
    item.value.get(key).and_then(|v| v.as_str())
}
