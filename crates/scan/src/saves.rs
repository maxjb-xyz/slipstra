//! Save folders of games in the game catalog (`catalog/games`) found on this computer.

use std::path::Path;

use serde::Serialize;
use slipstra_catalog::games::CatalogGame;
use slipstra_core::Os;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundSave {
    pub game: String,
    pub name: String,
    pub path: String,
    pub files: u64,
    pub size_bytes: u64,
}

/// Save folders that exist and hold at least one file.
pub fn scan<'a>(
    home: &Path,
    os: Os,
    games: impl IntoIterator<Item = &'a CatalogGame>,
) -> Vec<FoundSave> {
    let mut out = Vec::new();
    for game in games {
        let Some(paths) = game.saves.get(os) else {
            continue;
        };
        let Some(dir) = paths
            .all()
            .into_iter()
            .map(|p| home.join(p))
            .find(|p| p.is_dir())
        else {
            continue;
        };
        let (files, size_bytes) = measure(&dir, 0);
        if files > 0 {
            out.push(FoundSave {
                game: game.id.clone(),
                name: game.name.clone(),
                path: dir.to_string_lossy().into_owned(),
                files,
                size_bytes,
            });
        }
    }
    out
}

fn measure(dir: &Path, depth: u32) -> (u64, u64) {
    let (mut files, mut bytes) = (0, 0);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() && depth < 16 {
            let (f, b) = measure(&e.path(), depth + 1);
            files += f;
            bytes += b;
        } else if kind.is_file() {
            files += 1;
            bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
    (files, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_save_folders_with_files() {
        let home = tempfile::tempdir().unwrap();
        let games = slipstra_catalog::games::builtin();
        let dir = home.path().join(".config/StardewValley/Saves/Farm_1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Farm_1"), b"12345").unwrap();
        std::fs::create_dir_all(home.path().join(".factorio/saves")).unwrap();
        let got = scan(home.path(), Os::Linux, games.values());
        assert_eq!(got.len(), 1, "Factorio's folder is empty");
        assert_eq!(got[0].game, "stardew-valley");
        assert_eq!((got[0].files, got[0].size_bytes), (1, 5));
    }
}
