//! Developer setup: shell, dotfiles, git identity and command-line tools.
//!
//! Only names and paths are collected here. File contents are read when they are synced, and
//! SSH keys are never listed (only whether an SSH config exists).

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevSetup {
    pub shell: Option<String>,
    pub dotfiles: Vec<String>,
    pub git_name: Option<String>,
    pub git_email: Option<String>,
    pub tools: Vec<String>,
    /// Packages installed with `cargo install` and `npm install -g`.
    pub globals: Vec<GlobalPackage>,
    /// SSH key pairs in `~/.ssh` (names only), offered one by one and never by default.
    pub ssh_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct GlobalPackage {
    /// `cargo` or `npm`.
    pub manager: String,
    pub name: String,
}

/// Paths relative to the home folder that commonly hold a developer's configuration.
const DOTFILES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".zshrc",
    ".zprofile",
    ".profile",
    ".gitconfig",
    ".gitignore_global",
    ".vimrc",
    ".tmux.conf",
    ".inputrc",
    ".editorconfig",
    ".npmrc",
    ".ssh/config",
    ".config/fish/config.fish",
    ".config/nvim",
    ".config/starship.toml",
    ".config/alacritty",
    ".config/kitty",
    ".config/wezterm",
    ".config/ghostty",
    ".config/gh/config.yml",
    "Documents/PowerShell/Microsoft.PowerShell_profile.ps1",
];

const TOOLS: &[&str] = &[
    "git",
    "gh",
    "node",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "deno",
    "python3",
    "pip3",
    "uv",
    "cargo",
    "rustup",
    "go",
    "java",
    "dotnet",
    "ruby",
    "php",
    "docker",
    "podman",
    "kubectl",
    "helm",
    "terraform",
    "aws",
    "gcloud",
    "az",
    "brew",
    "code",
    "nvim",
    "vim",
    "tmux",
    "starship",
    "fzf",
    "rg",
    "jq",
    "wrangler",
    "pwsh",
];

pub fn scan() -> DevSetup {
    let home = home_dir();
    let mut setup = DevSetup {
        shell: detect_shell(),
        tools: tools_on_path(std::env::var_os("PATH").as_deref()),
        ..Default::default()
    };
    setup.globals = globals(&setup.tools);
    if let Some(home) = home {
        setup.dotfiles = dotfiles_in(&home);
        setup.ssh_keys = ssh_keys_in(&home.join(".ssh"));
        if let Ok(text) = std::fs::read_to_string(home.join(".gitconfig")) {
            let (name, email) = parse_git_identity(&text);
            setup.git_name = name;
            setup.git_email = email;
        }
    }
    setup
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn detect_shell() -> Option<String> {
    if cfg!(windows) {
        return Some("PowerShell".into());
    }
    let shell = std::env::var("SHELL").ok()?;
    Path::new(&shell)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

pub fn dotfiles_in(home: &Path) -> Vec<String> {
    DOTFILES
        .iter()
        .filter(|p| home.join(p).exists())
        .map(|p| p.to_string())
        .collect()
}

/// Private keys in an `.ssh` folder: files with a matching `.pub` next to them.
pub fn ssh_keys_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.ends_with(".pub") && !n.starts_with('.'))
        .filter(|n| dir.join(n).is_file() && dir.join(format!("{n}.pub")).is_file())
        .collect();
    out.sort();
    out
}

/// Known tools found on `PATH`.
pub fn tools_on_path(path: Option<&std::ffi::OsStr>) -> Vec<String> {
    let Some(path) = path else { return vec![] };
    let dirs: Vec<PathBuf> = std::env::split_paths(path).collect();
    let exe_suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    TOOLS
        .iter()
        .filter(|t| {
            dirs.iter().any(|d| {
                exe_suffixes
                    .iter()
                    .any(|s| d.join(format!("{t}{s}")).is_file())
            })
        })
        .map(|t| t.to_string())
        .collect()
}

fn output(cmd: &str, args: &[&str]) -> Option<String> {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let out = c.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn globals(tools: &[String]) -> Vec<GlobalPackage> {
    let has = |t: &str| tools.iter().any(|x| x == t);
    let mut out = Vec::new();
    if has("cargo") {
        if let Some(text) = output("cargo", &["install", "--list"]) {
            out.extend(
                parse_cargo_installs(&text)
                    .into_iter()
                    .map(|name| GlobalPackage {
                        manager: "cargo".into(),
                        name,
                    }),
            );
        }
    }
    if has("npm") {
        let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
        if let Some(text) = output(npm, &["ls", "-g", "--depth=0", "--json"]) {
            out.extend(
                parse_npm_globals(&text)
                    .into_iter()
                    .map(|name| GlobalPackage {
                        manager: "npm".into(),
                        name,
                    }),
            );
        }
    }
    out
}

/// Crate names from `cargo install --list`: unindented `name v1.2.3:` lines.
pub fn parse_cargo_installs(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.starts_with(char::is_whitespace))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// Package names from `npm ls -g --depth=0 --json`, without npm's own.
pub fn parse_npm_globals(text: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return vec![];
    };
    v["dependencies"]
        .as_object()
        .map(|deps| {
            deps.keys()
                .filter(|k| !matches!(k.as_str(), "npm" | "corepack"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// `[user] name` and `email` from a `.gitconfig`.
pub fn parse_git_identity(text: &str) -> (Option<String>, Option<String>) {
    let (mut in_user, mut name, mut email) = (false, None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_user = line.trim_start_matches('[').trim_end_matches(']').trim() == "user";
        } else if in_user {
            match line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("name", v)) => name = Some(v.trim_matches('"').to_string()),
                Some(("email", v)) => email = Some(v.trim_matches('"').to_string()),
                _ => {}
            }
        }
    }
    (name, email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_identity() {
        let text = "[core]\n\teditor = vim\n[user]\n\tname = Ada Lovelace\n\temail = \"ada@example.com\"\n[alias]\n\tname = nope\n";
        assert_eq!(
            parse_git_identity(text),
            (Some("Ada Lovelace".into()), Some("ada@example.com".into()))
        );
    }

    #[test]
    fn finds_ssh_key_pairs_only() {
        let d = tempfile::tempdir().unwrap();
        for f in [
            "id_ed25519",
            "id_ed25519.pub",
            "config",
            "known_hosts",
            "work",
            "work.pub",
            "lonely.pub",
        ] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        assert_eq!(ssh_keys_in(d.path()), ["id_ed25519", "work"]);
    }

    #[test]
    fn parses_global_packages() {
        let cargo = "ripgrep v14.1.0:\n    rg\ncargo-watch v8.5.2:\n    cargo-watch\n";
        assert_eq!(parse_cargo_installs(cargo), ["ripgrep", "cargo-watch"]);
        let npm = r#"{"name":"lib","dependencies":{"npm":{},"corepack":{},"typescript":{"version":"5.6.0"},"@biomejs/biome":{}}}"#;
        assert_eq!(parse_npm_globals(npm), ["@biomejs/biome", "typescript"]);
    }

    #[test]
    fn finds_dotfiles_and_tools() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(".zshrc"), "").unwrap();
        std::fs::create_dir_all(home.path().join(".config/nvim")).unwrap();
        assert_eq!(dotfiles_in(home.path()), vec![".zshrc", ".config/nvim"]);

        let bin = tempfile::tempdir().unwrap();
        let exe = if cfg!(windows) { "git.exe" } else { "git" };
        std::fs::write(bin.path().join(exe), "").unwrap();
        let path = std::env::join_paths([bin.path()]).unwrap();
        assert_eq!(tools_on_path(Some(&path)), vec!["git"]);
    }
}
