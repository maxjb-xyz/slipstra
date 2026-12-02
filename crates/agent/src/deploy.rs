//! `slipstra-agent deploy`: put this copy of the agent in place as the running one.
//!
//! The desktop app ships the agent inside its bundle and runs `deploy` from there when the
//! running agent is missing or a different version (after an app update). The agent runs
//! from its own folder in the data directory, never from inside the app bundle: an update
//! can then replace the bundle (or an AppImage that mounts somewhere new each run) while
//! the old agent is still running, and Windows never has to overwrite an exe that's in use.
//!
//! The restart is graceful: the running agent finishes any change in progress, saves its
//! sync state and stops taking changes before the service is stopped.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use slipstra_ipc::{Request, Response};

use crate::service;

/// Where the deployed agent lives.
pub fn target(data_dir: &Path) -> PathBuf {
    data_dir
        .join("bin")
        .join(format!("slipstra-agent{}", std::env::consts::EXE_SUFFIX))
}

/// The running agent's version, if one answers.
async fn running_version() -> Option<String> {
    let ask = slipstra_ipc::call(&Request::Ping);
    match tokio::time::timeout(Duration::from_secs(3), ask).await {
        Ok(Ok(Response::Pong { version })) => Some(version),
        _ => None,
    }
}

/// Copy `from` to `to` through a temporary file, so a half-written agent is never run.
/// Retries for a while: on Windows the old exe stays locked for a moment after it exits.
fn replace(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to.parent().context("agent path has no folder")?)?;
    let tmp = to.with_extension("new");
    std::fs::copy(from, &tmp).with_context(|| format!("copying to {}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match std::fs::rename(&tmp, to) {
            Ok(()) => return Ok(()),
            Err(e) if Instant::now() < deadline => {
                tracing::debug!(error = %e, "agent file still in use, retrying");
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e).with_context(|| format!("replacing {}", to.display()));
            }
        }
    }
}

pub async fn run() -> Result<()> {
    let me = std::env::current_exe()?;
    let version = env!("CARGO_PKG_VERSION");
    let to = target(&slipstra_apply::paths::data_dir());

    if let Some(running) = running_version().await {
        // Finish what it's doing and stop taking changes, then stop the service.
        match slipstra_ipc::call(&Request::Shutdown).await {
            Ok(Response::Ok) => {}
            Ok(Response::Error { message }) => {
                bail!("the running agent refused to stop: {message}")
            }
            other => tracing::warn!(
                ?other,
                running,
                "the running agent didn't confirm it stopped"
            ),
        }
    }
    service::stop();
    let deadline = Instant::now() + Duration::from_secs(15);
    while running_version().await.is_some() {
        if Instant::now() > deadline {
            bail!("the running agent didn't stop");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    if me != to {
        replace(&me, &to)?;
    }
    service::install_at(&to)?;

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match running_version().await {
            Some(v) if v == version => break,
            _ if Instant::now() > deadline => bail!("the new agent didn't start"),
            _ => tokio::time::sleep(Duration::from_millis(250)).await,
        }
    }
    println!("agent {version} running from {}", to.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployed_agent_lives_in_the_data_folder() {
        let t = target(Path::new("/data"));
        assert!(t.starts_with("/data/bin"));
        assert!(t
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("slipstra-agent"));
    }

    #[test]
    fn replace_swaps_in_a_complete_copy() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("new-agent");
        let to = dir.path().join("bin").join("agent");
        std::fs::write(&from, b"v2").unwrap();
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(&to, b"v1").unwrap();
        replace(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"v2");
        assert!(!to.with_extension("new").exists());
    }
}
