//! Where Slipstra keeps its data on each OS.

use std::path::PathBuf;

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Folders where package managers and per-user tools live, which a login service's PATH
/// leaves out: launchd starts the agent with only `/usr/bin:/bin:/usr/sbin:/sbin`, and a
/// systemd user unit doesn't read the shell's profile either. Without them the agent can't
/// find Homebrew, cargo or npm even when they're installed. Folders that don't exist yet are
/// kept, so a package manager Slipstra sets up is found straight away.
pub fn tool_dirs(home: Option<&std::path::Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        dirs.extend(
            ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"].map(PathBuf::from),
        );
    } else if cfg!(target_os = "linux") {
        dirs.extend(["/usr/local/bin", "/var/lib/flatpak/exports/bin"].map(PathBuf::from));
    }
    if let Some(h) = home {
        dirs.push(h.join(".cargo/bin"));
        if !cfg!(windows) {
            dirs.push(h.join(".local/bin"));
        }
        if cfg!(target_os = "linux") {
            dirs.push(h.join(".local/share/flatpak/exports/bin"));
        }
    }
    dirs
}

/// `path` with [`tool_dirs`] added after what's already there, each once.
pub fn with_tool_dirs(
    path: Option<&std::ffi::OsStr>,
    home: Option<&std::path::Path>,
) -> std::ffi::OsString {
    let mut all: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    for d in tool_dirs(home) {
        if !all.contains(&d) {
            all.push(d);
        }
    }
    std::env::join_paths(all).unwrap_or_else(|_| path.map(Into::into).unwrap_or_default())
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

#[cfg(test)]
mod tool_dir_tests {
    use super::*;

    #[test]
    fn tool_dirs_are_added_once_after_the_path() {
        let home = PathBuf::from("/home/u");
        let start = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let first = with_tool_dirs(Some(&start), Some(&home));
        let again = with_tool_dirs(Some(&first), Some(&home));
        assert_eq!(first, again);
        let dirs: Vec<PathBuf> = std::env::split_paths(&first).collect();
        assert_eq!(dirs[0], PathBuf::from("/usr/bin"));
        assert!(dirs.contains(&home.join(".cargo/bin")));
        if cfg!(target_os = "macos") {
            assert!(dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
        }
    }
}
