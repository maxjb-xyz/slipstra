//! Opening an installed app, for the brief's "Open" buttons.
//!
//! The app is found the way the scan finds it (its `.app` bundle on a Mac, its `.desktop`
//! file on Linux) and opened the way the OS opens apps: `open`, `gtk-launch`, or on Windows
//! the Start menu entry through `shell:AppsFolder`. Only catalog apps are opened, never a
//! path or command from outside.

use slipstra_catalog::{normalize, CatalogApp};
use slipstra_core::Os;
use slipstra_scan::FoundApp;

/// A command to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
}

fn launch(program: &str, args: &[&str]) -> Launch {
    Launch {
        program: program.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

fn names(app: &CatalogApp) -> Vec<String> {
    std::iter::once(&app.name)
        .chain(&app.aliases)
        .map(|n| normalize(n))
        .filter(|n| !n.is_empty())
        .collect()
}

/// How to open `app` on macOS or Linux, from the apps installed here.
pub fn command(os: Os, app: &CatalogApp, installed: &[FoundApp]) -> Option<Launch> {
    let wanted = names(app);
    let found = installed.iter().find(|f| {
        let file_is_flatpak = app
            .packages
            .flatpak
            .as_deref()
            .is_some_and(|id| f.source.ends_with(&format!("{id}.desktop")));
        file_is_flatpak || wanted.contains(&normalize(&f.name))
    });
    match os {
        Os::Macos => Some(match found {
            Some(f) if f.source.ends_with(".app") => launch("open", &[&f.source]),
            _ => launch("open", &["-a", &app.name]),
        }),
        Os::Linux => {
            if let Some(f) = found {
                let id = std::path::Path::new(&f.source)
                    .file_stem()?
                    .to_string_lossy()
                    .into_owned();
                return Some(launch("gtk-launch", &[&id]));
            }
            let flatpak = app.packages.flatpak.as_deref()?;
            Some(launch("flatpak", &["run", flatpak]))
        }
        Os::Windows => None,
    }
}

/// The Start menu entry for `app`, from `Get-StartApps` as JSON: its AppID.
pub fn windows_app_id(app: &CatalogApp, start_apps: &str) -> Option<String> {
    let list: serde_json::Value = serde_json::from_str(start_apps).ok()?;
    // One entry comes back as an object rather than a list.
    let list = match list {
        serde_json::Value::Array(a) => a,
        one => vec![one],
    };
    let entries: Vec<(String, String)> = list
        .iter()
        .filter_map(|e| {
            Some((
                normalize(e.get("Name")?.as_str()?),
                e.get("AppID")?.as_str()?.to_string(),
            ))
        })
        .collect();
    let wanted = names(app);
    entries
        .iter()
        .find(|(n, _)| wanted.contains(n))
        .or_else(|| {
            entries
                .iter()
                .find(|(n, _)| wanted.iter().any(|w| n.starts_with(w.as_str())))
        })
        .map(|(_, id)| id.clone())
}

/// Open `app` on this computer.
pub fn open(os: Os, app: &CatalogApp) -> Result<(), String> {
    let cmd = if os == Os::Windows {
        let out = quiet("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Get-StartApps | Select-Object Name, AppID | ConvertTo-Json -Compress",
            ])
            .output()
            .map_err(|e| format!("couldn't list the Start menu: {e}"))?;
        let id = windows_app_id(app, &String::from_utf8_lossy(&out.stdout))
            .ok_or_else(|| format!("{} isn't in the Start menu yet", app.name))?;
        launch("explorer.exe", &[&format!(r"shell:AppsFolder\{id}")])
    } else {
        command(os, app, &slipstra_scan::apps::installed())
            .ok_or_else(|| format!("{} isn't installed here yet", app.name))?
    };
    quiet(&cmd.program)
        .args(&cmd.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|e| format!("couldn't open {}: {e}", app.name))
}

fn quiet(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, source: &str) -> FoundApp {
        FoundApp {
            name: name.into(),
            version: None,
            source: source.into(),
        }
    }

    #[test]
    fn opens_the_installed_copy() {
        let catalog = slipstra_catalog::builtin();
        let discord = &catalog["discord"];
        let mac = [found("Discord", "/Applications/Discord.app")];
        assert_eq!(
            command(Os::Macos, discord, &mac).unwrap(),
            launch("open", &["/Applications/Discord.app"])
        );
        assert_eq!(
            command(Os::Macos, discord, &[]).unwrap(),
            launch("open", &["-a", "Discord"])
        );
        let linux = [found(
            "Discord",
            "/var/lib/flatpak/exports/share/applications/com.discordapp.Discord.desktop",
        )];
        assert_eq!(
            command(Os::Linux, discord, &linux).unwrap(),
            launch("gtk-launch", &["com.discordapp.Discord"])
        );
        assert_eq!(
            command(Os::Linux, discord, &[]).unwrap(),
            launch("flatpak", &["run", "com.discordapp.Discord"])
        );
    }

    #[test]
    fn finds_start_menu_entries() {
        let catalog = slipstra_catalog::builtin();
        let json = r#"[{"Name":"Spotify","AppID":"SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"},{"Name":"Discord","AppID":"com.squirrel.Discord.Discord"}]"#;
        assert_eq!(
            windows_app_id(&catalog["discord"], json).as_deref(),
            Some("com.squirrel.Discord.Discord")
        );
        let one = r#"{"Name":"Slack","AppID":"com.squirrel.slack.slack"}"#;
        assert_eq!(
            windows_app_id(&catalog["slack"], one).as_deref(),
            Some("com.squirrel.slack.slack")
        );
        assert_eq!(windows_app_id(&catalog["zoom"], json), None);
    }
}
