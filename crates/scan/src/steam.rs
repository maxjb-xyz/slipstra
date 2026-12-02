//! Steam library: installed games across all library folders, read from Steam's own files.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::vdf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamGame {
    pub app_id: u32,
    pub name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamLibrary {
    pub root: String,
    pub games: Vec<SteamGame>,
}

/// Tools and runtimes Steam installs alongside games; not something a person picks.
const NOT_GAMES: &[u32] = &[228980, 1070560, 1391110, 1493710, 1628350, 1826330, 2180100];

/// Find Steam on this machine and list its installed games.
pub fn scan() -> Option<SteamLibrary> {
    candidate_roots()
        .into_iter()
        .find(|r| r.join("steamapps").is_dir())
        .map(|root| scan_root(&root))
}

pub fn scan_root(root: &Path) -> SteamLibrary {
    let mut folders = vec![root.join("steamapps")];
    if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        folders.extend(
            library_folders(&text)
                .into_iter()
                .map(|p| p.join("steamapps")),
        );
    }
    folders.sort();
    folders.dedup();

    let mut games: Vec<SteamGame> = folders
        .iter()
        .filter_map(|f| std::fs::read_dir(f).ok())
        .flat_map(|entries| entries.flatten())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))
        })
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .filter_map(|t| parse_manifest(&t))
        .filter(|g| !NOT_GAMES.contains(&g.app_id))
        .collect();
    games.sort_by_key(|g| (g.name.to_lowercase(), g.app_id));
    games.dedup_by_key(|g| g.app_id);
    SteamLibrary {
        root: root.to_string_lossy().into_owned(),
        games,
    }
}

/// Library folder paths from `libraryfolders.vdf`.
pub fn library_folders(text: &str) -> Vec<PathBuf> {
    let Some(doc) = vdf::parse(text) else {
        return vec![];
    };
    let Some(folders) = doc
        .get("libraryfolders")
        .or_else(|| doc.get("LibraryFolders"))
        .and_then(|v| v.as_obj())
    else {
        return vec![];
    };
    folders
        .values()
        .filter_map(|v| match v {
            // Current format: { "path" "..." }. Old format: "1" "D:\\Games".
            vdf::Value::Obj(_) => v.get("path").and_then(|p| p.as_str()),
            vdf::Value::Str(s) => Some(s.as_str()),
        })
        .filter(|p| p.contains('/') || p.contains('\\'))
        .map(PathBuf::from)
        .collect()
}

/// One installed game from an `appmanifest_<id>.acf` file.
pub fn parse_manifest(text: &str) -> Option<SteamGame> {
    let doc = vdf::parse(text)?;
    let state = doc.get("AppState")?;
    let field = |k: &str| state.get(k).and_then(|v| v.as_str());
    Some(SteamGame {
        app_id: field("appid")?.parse().ok()?,
        name: field("name")?.to_string(),
        size_bytes: field("SizeOnDisk")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
    })
}

/// Where Steam keeps its files on this OS, most likely first.
pub fn candidate_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        if let Some(h) = &home {
            roots.push(h.join("Library/Application Support/Steam"));
        }
    } else if cfg!(windows) {
        #[cfg(windows)]
        if let Ok(p) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Valve\Steam")
            .and_then(|k| k.get_value::<String, _>("SteamPath"))
        {
            roots.push(PathBuf::from(p));
        }
        for var in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(p) = std::env::var_os(var) {
                roots.push(PathBuf::from(p).join("Steam"));
            }
        }
    } else if let Some(h) = &home {
        roots.push(h.join(".local/share/Steam"));
        roots.push(h.join(".steam/steam"));
        roots.push(h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#""AppState"
{
	"appid"		"570"
	"Universe"		"1"
	"name"		"Dota 2"
	"StateFlags"		"4"
	"SizeOnDisk"		"42000000000"
}"#;

    #[test]
    fn parses_manifest() {
        let g = parse_manifest(MANIFEST).unwrap();
        assert_eq!(g.app_id, 570);
        assert_eq!(g.name, "Dota 2");
        assert_eq!(g.size_bytes, 42_000_000_000);
    }

    #[test]
    fn parses_both_library_folder_formats() {
        let new = r#""libraryfolders" { "0" { "path" "/home/a/.local/share/Steam" } "1" { "path" "/mnt/games" } }"#;
        assert_eq!(library_folders(new).len(), 2);
        let old = r#""LibraryFolders" { "TimeNextStatsReport" "123" "1" "D:\\SteamLibrary" }"#;
        assert_eq!(
            library_folders(old),
            vec![PathBuf::from(r"D:\SteamLibrary")]
        );
    }

    #[test]
    fn scans_a_root_with_two_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Steam");
        let extra = dir.path().join("Games");
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        std::fs::create_dir_all(extra.join("steamapps")).unwrap();
        std::fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "0" {{ "path" "{}" }} "1" {{ "path" "{}" }} }}"#,
                root.display().to_string().replace('\\', "\\\\"),
                extra.display().to_string().replace('\\', "\\\\")
            ),
        )
        .unwrap();
        std::fs::write(root.join("steamapps/appmanifest_570.acf"), MANIFEST).unwrap();
        std::fs::write(
            extra.join("steamapps/appmanifest_1086940.acf"),
            r#""AppState" { "appid" "1086940" "name" "Baldur's Gate 3" "SizeOnDisk" "1" }"#,
        )
        .unwrap();
        std::fs::write(
            extra.join("steamapps/appmanifest_228980.acf"),
            r#""AppState" { "appid" "228980" "name" "Steamworks Common Redistributables" }"#,
        )
        .unwrap();
        let lib = scan_root(&root);
        let names: Vec<_> = lib.games.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, vec!["Baldur's Gate 3", "Dota 2"]);
    }
}
