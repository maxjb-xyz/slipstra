//! Where Slipstra keeps its data on each OS.

use std::path::PathBuf;

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The agent's data folder: Timeline, applied state, snapshots.
///
/// - Windows: `%LOCALAPPDATA%\Slipstra`
/// - macOS: `~/Library/Application Support/Slipstra`
/// - Linux: `$XDG_DATA_HOME/slipstra` or `~/.local/share/slipstra`
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SLIPSTRA_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Slipstra"))
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Application Support/Slipstra"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("slipstra"))
            .or_else(|| home().map(|h| h.join(".local/share/slipstra")))
    };
    base.unwrap_or_else(|| std::env::temp_dir().join("slipstra"))
}

/// This computer's id, made once and kept in the data folder. Accounts replace it with an
/// approved device id later; until then it scopes "only on this computer" overrides.
pub fn device_id(data_dir: &std::path::Path) -> std::io::Result<String> {
    let path = data_dir.join("device-id");
    match std::fs::read_to_string(&path) {
        Ok(id) if !id.trim().is_empty() => Ok(id.trim().to_string()),
        _ => {
            std::fs::create_dir_all(data_dir)?;
            let id = uuid::Uuid::new_v4().to_string();
            std::fs::write(&path, &id)?;
            Ok(id)
        }
    }
}
