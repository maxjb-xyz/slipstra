//! Keeping Slipstra itself up to date.
//!
//! - **The app** checks the update manifest shortly after starting and then every six hours.
//!   A signed update is downloaded in the background. If the window is closed (the app is
//!   only in the tray), it's installed and the app restarts right away; otherwise the
//!   Settings page and the tray offer "Restart to update".
//! - **The agent** ships inside the app. When the app starts and the running agent is
//!   missing or a different version, it runs the bundled `slipstra-agent deploy`, which
//!   stops the old agent gracefully and starts the new one (see `crates/agent/src/deploy.rs`).
//!
//! Releases are signed with the updater key. The release workflow writes the public half into
//! the app's config (`plugins.updater.pubkey`); a build without it never checks for updates.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use slipstra_ipc::{Request, Response};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

const FIRST_CHECK: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

/// Whether this build carries the updater's public key.
pub fn enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .is_some_and(|k| !k.trim().is_empty())
}

/// The update manifest on the Slipstra API.
pub fn manifest_url(api_url: &str) -> String {
    format!("{}/v1/updates/latest.json", api_url.trim_end_matches('/'))
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    /// This build has no updater key (a development build).
    Disabled,
    Idle,
    Checking,
    UpToDate,
    Downloading {
        version: String,
    },
    /// Downloaded and verified; installed when the app restarts.
    Ready {
        version: String,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub current: String,
    #[serde(flatten)]
    pub status: Status,
}

pub struct Updates {
    status: Mutex<Status>,
    ready: Mutex<Option<(Update, Vec<u8>)>>,
    /// One check at a time.
    checking: tokio::sync::Mutex<()>,
}

impl Updates {
    pub fn new(enabled: bool) -> Self {
        Self {
            status: Mutex::new(if enabled {
                Status::Idle
            } else {
                Status::Disabled
            }),
            ready: Mutex::new(None),
            checking: tokio::sync::Mutex::new(()),
        }
    }

    pub fn report(&self, current: &str) -> Report {
        Report {
            current: current.to_string(),
            status: self
                .status
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        }
    }
}

fn set<R: Runtime>(app: &AppHandle<R>, status: Status) {
    let updates = app.state::<Updates>();
    *updates.status.lock().unwrap_or_else(|p| p.into_inner()) = status;
    let report = updates.report(&app.package_info().version.to_string());
    let _ = app.emit("update-status", report);
}

/// Check for an update and download it. Returns whether one is ready to install.
pub async fn check<R: Runtime>(app: &AppHandle<R>, api_url: &str) -> bool {
    if !enabled(app) {
        return false;
    }
    let updates = app.state::<Updates>();
    let _one = updates.checking.lock().await;
    if updates
        .ready
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some()
    {
        return true;
    }
    set(app, Status::Checking);
    let found = async {
        let url = manifest_url(api_url).parse().map_err(|e| format!("{e}"))?;
        let updater = app
            .updater_builder()
            .endpoints(vec![url])
            .map_err(|e| e.to_string())?
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;
    let update = match found {
        Ok(Some(u)) => u,
        Ok(None) => {
            set(app, Status::UpToDate);
            return false;
        }
        Err(message) => {
            tracing_warn(&message);
            set(app, Status::Failed { message });
            return false;
        }
    };
    let version = update.version.clone();
    set(
        app,
        Status::Downloading {
            version: version.clone(),
        },
    );
    // `download` verifies the signature before returning the bytes.
    match update.download(|_, _| {}, || {}).await {
        Ok(bytes) => {
            *updates.ready.lock().unwrap_or_else(|p| p.into_inner()) = Some((update, bytes));
            set(app, Status::Ready { version });
            true
        }
        Err(e) => {
            let message = e.to_string();
            tracing_warn(&message);
            set(app, Status::Failed { message });
            false
        }
    }
}

fn tracing_warn(message: &str) {
    eprintln!("slipstra: update check failed: {message}");
}

/// Install the downloaded update and start the new version. On Windows the installer
/// takes over and the app exits; elsewhere the app restarts itself.
pub fn install_and_restart<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let ready = app
        .state::<Updates>()
        .ready
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    let Some((update, bytes)) = ready else {
        return Err("no update is ready".into());
    };
    if let Err(e) = update.install(&bytes) {
        set(
            app,
            Status::Failed {
                message: e.to_string(),
            },
        );
        return Err(e.to_string());
    }
    app.restart();
}

fn window_visible<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

/// Check now and then forever. When nobody's looking at the window, finish the update
/// straight away; otherwise leave it for the person to restart.
pub fn spawn<R: Runtime>(app: AppHandle<R>, api_url: String) {
    if !enabled(&app) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            if check(&app, &api_url).await && !window_visible(&app) {
                let _ = install_and_restart(&app);
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// The agent bundled next to the app's executable, if this build has one.
pub fn bundled_agent() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let path = dir.join(format!("slipstra-agent{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

/// Make sure the agent that's running is the one this app shipped with: start it if it
/// isn't running, and replace it gracefully after an update.
pub async fn ensure_agent(app_version: &str) -> Result<(), String> {
    let Some(agent) = bundled_agent() else {
        // A development build: the agent is run by hand.
        return Ok(());
    };
    let running = match slipstra_ipc::call(&Request::Ping).await {
        Ok(Response::Pong { version }) => Some(version),
        _ => None,
    };
    if running.as_deref() == Some(app_version) {
        return Ok(());
    }
    let out = tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(agent);
        cmd.arg("deploy");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window flashing up.
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output()
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_lives_on_the_api() {
        assert_eq!(
            manifest_url("https://api.slipstra.dev/"),
            "https://api.slipstra.dev/v1/updates/latest.json"
        );
    }

    #[test]
    fn status_serializes_for_the_ui() {
        let r = Report {
            current: "0.1.0".into(),
            status: Status::Ready {
                version: "0.2.0".into(),
            },
        };
        assert_eq!(
            serde_json::to_value(r).unwrap(),
            serde_json::json!({"current": "0.1.0", "state": "ready", "version": "0.2.0"})
        );
    }
}
