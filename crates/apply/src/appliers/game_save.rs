//! Game saves no cloud keeps. Item `game_save:<game id>`, value
//! `{ "game": "stardew-valley", "sha256": "...", "chunks": [...], "bytes": n }`: the save
//! folder packed into one archive (see [`pack`]), which travels as file chunks (ADR 0006).
//!
//! The catalog (`catalog/games`) says where each OS keeps the game's saves. Applying writes
//! every file in the archive into that folder and leaves other files there alone, so a save
//! slot only this computer has survives. It waits while the game is running. Undo puts back
//! the files it replaced and removes the ones it added.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use slipstra_catalog::games::CatalogGame;
use slipstra_core::plan::Action;
use slipstra_core::{Category, Item, Os};

use super::file::{remove_if_present, write_atomic, FileApplier, MAX_SNAPSHOT};
use super::str_field;
use crate::shell::Shell;
use crate::{failed, Applier, Result};

pub const PREFIX: &str = "game_save:";
const MAGIC: &[u8] = b"SLIPSTRA-SAVES-1\n";
const MAX_FILES: usize = 10_000;

/// Pack every file under `dir` into one archive, in path order so the same folder always
/// packs the same. Paths use forward slashes. Links are skipped.
pub fn pack(dir: &Path) -> std::io::Result<Vec<u8>> {
    let mut files = Vec::new();
    walk(dir, String::new(), &mut files)?;
    files.sort();
    let mut out = MAGIC.to_vec();
    let mut total = 0u64;
    for rel in files {
        let bytes = std::fs::read(dir.join(&rel))?;
        total += bytes.len() as u64;
        if total > MAX_SNAPSHOT {
            return Err(std::io::Error::other("the saves are over 8 MB"));
        }
        out.extend((rel.len() as u32).to_le_bytes());
        out.extend(rel.as_bytes());
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(bytes);
    }
    Ok(out)
}

fn walk(dir: &Path, prefix: String, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if kind.is_dir() {
            walk(&entry.path(), rel, out)?;
        } else if kind.is_file() {
            out.push(rel);
            if out.len() > MAX_FILES {
                return Err(std::io::Error::other("too many files in the save folder"));
            }
        }
    }
    Ok(())
}

fn take(n: usize, rest: &mut &[u8]) -> std::result::Result<Vec<u8>, String> {
    if rest.len() < n {
        return Err("the save archive is cut short".into());
    }
    let (head, tail) = rest.split_at(n);
    *rest = tail;
    Ok(head.to_vec())
}

/// The files in an archive, by relative path. Refuses paths that would leave the folder.
pub fn unpack(bytes: &[u8]) -> std::result::Result<BTreeMap<String, Vec<u8>>, String> {
    let mut rest = bytes.strip_prefix(MAGIC).ok_or("not a save archive")?;
    let mut out = BTreeMap::new();
    while !rest.is_empty() {
        let len = u32::from_le_bytes(take(4, &mut rest)?.try_into().unwrap_or_default());
        let rel = String::from_utf8(take(len as usize, &mut rest)?)
            .map_err(|_| "a save file name isn't text")?;
        if !safe_relative(&rel) {
            return Err(format!("unsafe path in save archive: {rel}"));
        }
        let size = u64::from_le_bytes(take(8, &mut rest)?.try_into().unwrap_or_default());
        let data = take(usize::try_from(size).map_err(|e| e.to_string())?, &mut rest)?;
        out.insert(rel, data);
    }
    Ok(out)
}

fn safe_relative(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.contains('\\')
        && !rel.contains(':')
        && rel
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The save folder of `game` on `os`: the first listed that exists, else the first.
pub fn save_dir(game: &CatalogGame, os: Os, home: &Path) -> Option<PathBuf> {
    let paths = game.saves.get(os)?.all();
    paths
        .iter()
        .map(|p| home.join(p))
        .find(|p| p.is_dir())
        .or_else(|| paths.first().map(|p| home.join(p)))
}

pub struct GameSaves {
    os: Os,
    shell: Arc<dyn Shell>,
    games: BTreeMap<String, CatalogGame>,
    home: Option<PathBuf>,
    files: FileApplier,
}

impl GameSaves {
    pub fn new(
        os: Os,
        shell: Arc<dyn Shell>,
        games: BTreeMap<String, CatalogGame>,
        home: Option<PathBuf>,
        files: FileApplier,
    ) -> Self {
        Self {
            os,
            shell,
            games,
            home,
            files,
        }
    }

    fn game(&self, item: &Item) -> std::result::Result<&CatalogGame, String> {
        let id = str_field(item, "game").ok_or("no game named")?;
        self.games
            .get(id)
            .ok_or_else(|| format!("{id} isn't in the game catalog yet"))
    }

    fn dir(&self, item: &Item) -> std::result::Result<PathBuf, String> {
        let game = self.game(item)?;
        let home = self.home.as_deref().ok_or("no home folder")?;
        save_dir(game, self.os, home)
            .ok_or_else(|| format!("{} keeps no saves Slipstra knows of on this OS", game.name))
    }

    fn archive(&self, item: &Item) -> std::result::Result<BTreeMap<String, Vec<u8>>, String> {
        let bytes = self.files.content(item)?;
        unpack(&bytes)
    }

    fn running(&self, game: &CatalogGame) -> bool {
        let Some(name) = game.process.get(self.os) else {
            return false;
        };
        match self.os {
            Os::Windows => self
                .shell
                .run("tasklist", &["/FI", &format!("IMAGENAME eq {name}"), "/NH"])
                .is_ok_and(|o| o.stdout.to_lowercase().contains(&name.to_lowercase())),
            _ => self
                .shell
                .run("pgrep", &["-x", name])
                .is_ok_and(|o| o.success),
        }
    }
}

impl Applier for GameSaves {
    fn name(&self) -> &'static str {
        "game-save"
    }

    fn handles(&self, item: &Item) -> bool {
        item.category == Category::GameSave && item.id.starts_with(PREFIX)
    }

    fn describe(&self, action: &Action, item: &Item) -> String {
        let name = self
            .game(item)
            .map_or_else(|_| item.id.clone(), |g| g.name.clone());
        match action {
            Action::Remove => format!("stop syncing {name} saves (left as they are)"),
            _ => format!("bring over {name} saves"),
        }
    }

    fn check(&self, action: &Action, item: &Item) -> std::result::Result<(), String> {
        self.dir(item)?;
        if *action == Action::Remove {
            return Ok(());
        }
        self.archive(item)?;
        let game = self.game(item)?;
        if self.running(game) {
            return Err(format!("waiting until {} is closed", game.name));
        }
        Ok(())
    }

    fn capture(&self, item: &Item) -> Result<Value> {
        let (Ok(dir), Ok(archive)) = (self.dir(item), self.archive(item)) else {
            return Ok(Value::Null);
        };
        let mut before = Map::new();
        for rel in archive.keys() {
            let was = match std::fs::read(dir.join(rel)) {
                Ok(bytes) => Value::String(base64::engine::general_purpose::STANDARD.encode(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Null,
                Err(e) => return Err(e.into()),
            };
            before.insert(rel.clone(), was);
        }
        Ok(json!({ "files": before }))
    }

    fn apply(&self, item: &Item) -> Result<()> {
        let dir = self.dir(item).map_err(failed)?;
        for (rel, bytes) in self.archive(item).map_err(failed)? {
            write_atomic(&dir.join(rel), &bytes)?;
        }
        Ok(())
    }

    fn remove(&self, _item: &Item) -> Result<()> {
        Ok(())
    }

    fn restore(&self, item: &Item, before: &Value) -> Result<()> {
        let Some(files) = before.get("files").and_then(Value::as_object) else {
            return Ok(());
        };
        let dir = self.dir(item).map_err(failed)?;
        for (rel, was) in files {
            if !safe_relative(rel) {
                continue;
            }
            let path = dir.join(rel);
            match was.as_str() {
                Some(b64) => {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(b64)
                        .map_err(|e| failed(format!("snapshot is damaged: {e}")))?;
                    write_atomic(&path, &bytes)?;
                }
                None => remove_if_present(&path)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_the_same_folder_the_same_way() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Farm_1")).unwrap();
        std::fs::write(d.path().join("Farm_1/Farm_1"), b"<save/>").unwrap();
        std::fs::write(d.path().join("SaveGameInfo"), b"info").unwrap();
        let a = pack(d.path()).unwrap();
        assert_eq!(a, pack(d.path()).unwrap());
        let files = unpack(&a).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files["Farm_1/Farm_1"], b"<save/>");
        assert_eq!(unpack(MAGIC).unwrap().len(), 0);
    }

    #[test]
    fn refuses_archives_that_escape_the_folder() {
        let mut a = MAGIC.to_vec();
        let rel = b"../evil";
        a.extend((rel.len() as u32).to_le_bytes());
        a.extend(rel);
        a.extend(1u64.to_le_bytes());
        a.push(b'x');
        assert!(unpack(&a).is_err());
        assert!(unpack(&a[..a.len() - 1]).is_err());
        assert!(unpack(b"nope").is_err());
    }
}
