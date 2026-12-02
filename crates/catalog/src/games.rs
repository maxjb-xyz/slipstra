//! Games whose saves Slipstra can carry between computers, loaded from
//! `catalog/games/*.yaml`. Meant for saves no cloud keeps: games without Steam Cloud, and
//! games from stores that don't sync saves.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::{plain_relative, CatalogError, Paths, PerOs};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogGame {
    pub id: String,
    pub name: String,
    /// The save folder on each OS, relative to home. With several, the first that exists
    /// is used (on Windows, `Documents` may have moved into OneDrive).
    pub saves: PerOs<Paths>,
    /// The game's process on each OS, so saves aren't replaced while it's running.
    #[serde(default)]
    pub process: PerOs<String>,
}

/// Parse and validate one game file.
pub fn parse(file: &str, text: &str) -> Result<CatalogGame, CatalogError> {
    let game: CatalogGame = serde_yaml::from_str(text).map_err(|source| CatalogError::Parse {
        file: file.into(),
        source,
    })?;
    let invalid = |problem: &str| CatalogError::Invalid {
        file: file.into(),
        problem: problem.into(),
    };
    if file != format!("{}.yaml", game.id) {
        return Err(invalid("file name must be <id>.yaml"));
    }
    if !game
        .id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(invalid("id must be lowercase letters, digits and dashes"));
    }
    let paths: Vec<&str> = game.saves.values().flat_map(Paths::all).collect();
    if paths.is_empty() || !paths.iter().all(|p| plain_relative(p)) {
        return Err(invalid(
            "save folders must be relative to home, with forward slashes",
        ));
    }
    Ok(game)
}

/// Load and validate every `*.yaml` file in `dir`, keyed by id.
pub fn load(dir: &Path) -> Result<BTreeMap<String, CatalogGame>, CatalogError> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .collect();
    paths.sort();
    let mut out = BTreeMap::new();
    for path in paths {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let game = parse(&file, &std::fs::read_to_string(&path)?)?;
        out.insert(game.id.clone(), game);
    }
    Ok(out)
}

/// The games built into this binary from `catalog/games` at compile time.
pub fn builtin() -> BTreeMap<String, CatalogGame> {
    crate::BUILTIN_GAMES
        .iter()
        .map(|(file, text)| {
            let game = parse(file, text).expect("catalog is validated by tests at build time");
            (game.id.clone(), game)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_games_are_valid() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalog/games");
        let games = load(&dir).unwrap();
        assert!(games.len() >= 5);
        assert_eq!(builtin(), games);
        let sv = &games["stardew-valley"];
        assert_eq!(
            sv.saves.get(slipstra_core::Os::Linux).unwrap().all(),
            [".config/StardewValley/Saves"]
        );
    }

    #[test]
    fn rejects_paths_outside_home() {
        let bad = "id: g\nname: G\nsaves:\n  linux: /etc\n";
        assert!(parse("g.yaml", bad).is_err());
        let none = "id: g\nname: G\nsaves: {}\n";
        assert!(parse("g.yaml", none).is_err());
    }
}
