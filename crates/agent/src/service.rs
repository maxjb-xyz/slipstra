//! Install the agent as a user-level login service: a LaunchAgent on macOS, a systemd user
//! unit on Linux, a logon scheduled task on Windows. It runs as the signed-in user, never as
//! root or SYSTEM, so it can reach the clipboard, keychain and desktop session.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

pub const LABEL: &str = "dev.slipstra.agent";
pub const SYSTEMD_UNIT: &str = "slipstra-agent.service";
pub const WINDOWS_TASK: &str = "Slipstra Agent";

pub fn launch_agent_plist(exe: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Background</string>
</dict>
</plist>
"#,
        xml_escape(&exe.to_string_lossy())
    )
}

pub fn systemd_unit(exe: &Path) -> String {
    format!(
        "[Unit]\nDescription=Slipstra agent\nAfter=graphical-session.target\n\n[Service]\nExecStart=\"{}\" run\nRestart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n",
        exe.display()
    )
}

pub fn schtasks_create_args(exe: &Path) -> Vec<String> {
    vec![
        "/Create".into(),
        "/TN".into(),
        WINDOWS_TASK.into(),
        "/TR".into(),
        format!("\"{}\" run", exe.display()),
        "/SC".into(),
        "ONLOGON".into(),
        "/RL".into(),
        "LIMITED".into(),
        "/F".into(),
    ]
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .context("HOME is not set")
}

fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(cmd)
        .args(args)
        .status()
        .with_context(|| format!("running {cmd}"))?;
    if !status.success() {
        bail!("{cmd} {} failed with {status}", args.join(" "));
    }
    Ok(())
}

/// Where the service definition lives, for status output.
pub fn definition_path() -> Result<PathBuf> {
    Ok(if cfg!(target_os = "macos") {
        home()?.join(format!("Library/LaunchAgents/{LABEL}.plist"))
    } else if cfg!(windows) {
        PathBuf::from(format!(r"Task Scheduler\{WINDOWS_TASK}"))
    } else {
        home()?.join(".config/systemd/user").join(SYSTEMD_UNIT)
    })
}

pub fn install() -> Result<()> {
    install_at(&std::env::current_exe()?)
}

/// Start `exe` at every login, and now.
pub fn install_at(exe: &Path) -> Result<()> {
    let exe = exe.to_path_buf();
    if cfg!(target_os = "macos") {
        let path = definition_path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, launch_agent_plist(&exe))?;
        let p = path.to_string_lossy().into_owned();
        // Unload a previous copy first so the new definition takes effect.
        let _ = run("launchctl", &["unload", &p]);
        run("launchctl", &["load", "-w", &p])
    } else if cfg!(windows) {
        let args = schtasks_create_args(&exe);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run("schtasks", &args)?;
        run("schtasks", &["/Run", "/TN", WINDOWS_TASK])
    } else {
        let path = definition_path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        std::fs::write(&path, systemd_unit(&exe))?;
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", "--now", SYSTEMD_UNIT])
    }
}

/// Stop the running agent without starting it again until the next `install_at`. Errors are
/// ignored: the service may not be installed.
pub fn stop() {
    if cfg!(target_os = "macos") {
        if let Ok(path) = definition_path() {
            // Unloading stops it; KeepAlive would restart it after a plain kill.
            let _ = run("launchctl", &["unload", &path.to_string_lossy()]);
        }
    } else if cfg!(windows) {
        let _ = run("schtasks", &["/End", "/TN", WINDOWS_TASK]);
    } else {
        let _ = run("systemctl", &["--user", "stop", SYSTEMD_UNIT]);
    }
}

pub fn uninstall() -> Result<()> {
    if cfg!(target_os = "macos") {
        let path = definition_path()?;
        let _ = run("launchctl", &["unload", &path.to_string_lossy()]);
        let _ = std::fs::remove_file(path);
        Ok(())
    } else if cfg!(windows) {
        let _ = run("schtasks", &["/End", "/TN", WINDOWS_TASK]);
        run("schtasks", &["/Delete", "/TN", WINDOWS_TASK, "/F"])
    } else {
        let _ = run("systemctl", &["--user", "disable", "--now", SYSTEMD_UNIT]);
        let _ = std::fs::remove_file(definition_path()?);
        run("systemctl", &["--user", "daemon-reload"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_runs_the_agent_and_escapes_the_path() {
        let p = launch_agent_plist(Path::new("/Applications/A & B.app/agent"));
        assert!(p.contains("<string>dev.slipstra.agent</string>"));
        assert!(p.contains("<string>/Applications/A &amp; B.app/agent</string>"));
        assert!(p.contains("<string>run</string>"));
    }

    #[test]
    fn systemd_unit_restarts_and_starts_with_the_session() {
        let u = systemd_unit(Path::new("/opt/slipstra/slipstra-agent"));
        assert!(u.contains("ExecStart=\"/opt/slipstra/slipstra-agent\" run"));
        assert!(u.contains("WantedBy=default.target"));
    }

    #[test]
    fn schtasks_runs_at_logon_without_elevation() {
        let a = schtasks_create_args(Path::new(r"C:\Slipstra\slipstra-agent.exe"));
        assert!(a.windows(2).any(|w| w == ["/SC", "ONLOGON"]));
        assert!(a.windows(2).any(|w| w == ["/RL", "LIMITED"]));
    }
}
