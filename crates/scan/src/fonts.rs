//! Fonts the person installed for themselves (not the ones that ship with the OS).

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Font {
    pub file: String,
    pub path: String,
    pub size_bytes: u64,
}

const EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc", "woff", "woff2"];

pub fn scan() -> Vec<Font> {
    let mut out: Vec<Font> = user_font_dirs().iter().flat_map(|d| fonts_in(d)).collect();
    out.sort();
    out
}

fn user_font_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(|l| vec![PathBuf::from(l).join(r"Microsoft\Windows\Fonts")])
            .unwrap_or_default()
    } else if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if cfg!(target_os = "macos") {
            vec![home.join("Library/Fonts")]
        } else {
            vec![home.join(".local/share/fonts"), home.join(".fonts")]
        }
    } else {
        vec![]
    }
}

/// Font files under `dir`, one level of subfolders deep (Linux font folders are often nested).
pub fn fonts_in(dir: &Path) -> Vec<Font> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            if let Ok(inner) = std::fs::read_dir(&path) {
                out.extend(inner.flatten().filter_map(|e| font(&e.path())));
            }
        } else if let Some(f) = font(&path) {
            out.push(f);
        }
    }
    out
}

fn font(path: &Path) -> Option<Font> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !EXTENSIONS.contains(&ext.as_str()) {
        return None;
    }
    Some(Font {
        file: path.file_name()?.to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_font_files_including_one_level_down() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Inter.ttf"), b"x").unwrap();
        std::fs::write(dir.path().join("readme.txt"), b"x").unwrap();
        std::fs::create_dir(dir.path().join("JetBrainsMono")).unwrap();
        std::fs::write(dir.path().join("JetBrainsMono/JBM-Regular.OTF"), b"xy").unwrap();
        let mut files: Vec<_> = fonts_in(dir.path()).into_iter().map(|f| f.file).collect();
        files.sort();
        assert_eq!(files, vec!["Inter.ttf", "JBM-Regular.OTF"]);
    }
}
