//! Clipboard history: a thread watches the clipboard and records copies in the synced
//! profile while clipboard sync is on; fresh copies from other computers go on this
//! clipboard. Images are uploaded encrypted to R2 and cached here. The rules live in
//! `slipstra_clipboard`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slipstra_clipboard::{self as clip, Content, Image};
use slipstra_core::Item;
use slipstra_sync::replica::now_millis;
use tracing::{debug, info, warn};

use crate::State;

/// How often the clipboard is looked at. macOS and Windows keep a change counter, which is
/// cheap to read, so a copy is picked up within a quarter second. Linux has none: the text
/// itself is read and compared, so it's looked at a little less often.
const POLL: Duration = if cfg!(any(target_os = "macos", windows)) {
    Duration::from_millis(250)
} else {
    Duration::from_millis(400)
};

pub struct Handle {
    tx: Mutex<Sender<Content>>,
    rx: Mutex<Option<Receiver<Content>>>,
    /// Whether this computer's clipboard could be opened.
    pub available: AtomicBool,
    /// When something was last copied here.
    last_local: AtomicU64,
    /// When the last copy put on this clipboard from another computer was made.
    delivered: AtomicU64,
    name: String,
    cache: PathBuf,
}

impl Handle {
    pub fn new(data_dir: &std::path::Path) -> Self {
        let (tx, rx) = channel();
        Self {
            tx: Mutex::new(tx),
            rx: Mutex::new(Some(rx)),
            available: AtomicBool::new(false),
            last_local: AtomicU64::new(0),
            delivered: AtomicU64::new(0),
            name: host_name(),
            cache: data_dir.join("clipboard-images"),
        }
    }

    /// Put text or an image on this computer's clipboard.
    pub fn set(&self, content: Content) -> Result<(), String> {
        if !self.available.load(Ordering::Relaxed) {
            return Err("this computer's clipboard isn't available to Slipstra".into());
        }
        self.tx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .send(content)
            .map_err(|_| "the clipboard watcher stopped".to_string())
    }

    fn cached(&self, blob: &str) -> PathBuf {
        self.cache.join(format!("{blob}.png"))
    }

    fn store(&self, blob: &str, png: &[u8]) {
        let write = std::fs::create_dir_all(&self.cache)
            .and_then(|_| std::fs::write(self.cached(blob), png));
        if let Err(e) = write {
            debug!(error = %e, "couldn't cache a clipboard image");
        }
    }

    /// Drop cached images the history no longer has.
    pub fn tidy(&self, items: &[Item]) {
        let live: Vec<&str> = clip::history(items)
            .into_iter()
            .filter_map(clip::blob)
            .collect();
        let Ok(dir) = std::fs::read_dir(&self.cache) else {
            return;
        };
        for f in dir.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let blob = name.trim_end_matches(".png");
            if !live.contains(&blob) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

pub(crate) fn host_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "a computer".into())
}

/// How long to wait before trying the clipboard again when it can't be opened.
const RETRY: Duration = Duration::from_secs(10);
/// Failed reads in a row (about 15 seconds) before the clipboard is opened again.
const REOPEN_AFTER: u32 = 20;

/// Open the clipboard, waiting until there is one. The agent can start before the desktop
/// session (at login, as a service), so a missing display is retried rather than final.
fn open_board() -> Box<dyn clip::Clipboard> {
    let mut logged = false;
    loop {
        session_env();
        match clip::system() {
            Ok(b) => {
                info!("watching the clipboard");
                return b;
            }
            Err(e) => {
                if !logged {
                    info!(error = %e, "the clipboard isn't available yet; trying again");
                    logged = true;
                }
                std::thread::sleep(RETRY);
            }
        }
    }
}

/// On Linux the agent runs as a user service, which may have started before the desktop
/// session told systemd its display. Take the display settings from systemd when missing.
#[cfg(all(unix, not(target_os = "macos")))]
fn session_env() {
    const KEYS: [&str; 4] = [
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
    ];
    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some() {
        return;
    }
    let Ok(out) = std::process::Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
    else {
        return;
    };
    for (key, value) in session_vars(&String::from_utf8_lossy(&out.stdout), &KEYS) {
        if std::env::var_os(&key).is_none() {
            // Only the clipboard thread reads these, and it is the one setting them.
            std::env::set_var(key, value);
        }
    }
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn session_env() {}

/// The `KEY=value` lines of `systemctl --user show-environment` for the given keys.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn session_vars(output: &str, keys: &[&str]) -> Vec<(String, String)> {
    output
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, v)| keys.contains(k) && !v.is_empty())
        .map(|(k, v)| {
            (
                k.to_string(),
                v.trim_matches(|c| c == '\'' || c == '"').to_string(),
            )
        })
        .collect()
}

/// Start the watcher thread. It waits for a clipboard if there isn't one yet (a session
/// that hasn't started, a server without a display) and opens it again if it goes away.
pub fn spawn(state: Arc<State>) {
    let Some(rx) = state
        .clip
        .rx
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    else {
        return;
    };
    let rt = tokio::runtime::Handle::current();
    let started = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            let mut board = open_board();
            state.clip.available.store(true, Ordering::Relaxed);
            let mut failures = 0u32;
            loop {
                match rx.recv_timeout(POLL) {
                    Ok(content) => {
                        if let Err(e) = board.set(&content) {
                            warn!(error = %e, "couldn't set the clipboard");
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                match board.changed() {
                    Ok(Some(copied)) if clip::keep(&copied) => {
                        failures = 0;
                        rt.block_on(record(&state, copied.content));
                    }
                    Ok(Some(_)) => debug!("left a copy out of clipboard history"),
                    Ok(None) => failures = 0,
                    Err(e) => {
                        debug!(error = %e, "couldn't read the clipboard");
                        failures += 1;
                        if failures >= REOPEN_AFTER {
                            state.clip.available.store(false, Ordering::Relaxed);
                            board = open_board();
                            state.clip.available.store(true, Ordering::Relaxed);
                            failures = 0;
                        }
                    }
                }
            }
        });
    if let Err(e) = started {
        warn!(error = %e, "couldn't start the clipboard watcher");
    }
}

/// Whether clipboard sync is running and switched on.
async fn enabled(state: &State) -> bool {
    match state.sync.lock().await.as_ref() {
        Some(rt) => clip::enabled(rt.replica.lock().unwrap_or_else(|p| p.into_inner()).items()),
        None => false,
    }
}

/// Record a copy made here, and prune the history.
async fn record(state: &Arc<State>, content: Content) {
    if !enabled(state).await {
        return;
    }
    let now = now_millis();
    state.clip.last_local.store(now, Ordering::Relaxed);
    let entry = match &content {
        Content::Text(text) => clip::entry(text, &state.ctx.device_id, &state.clip.name, now),
        Content::Image(img) => match upload(state, img).await {
            Ok(blob) => clip::image_entry(img, &blob, &state.ctx.device_id, &state.clip.name, now),
            Err(e) => {
                warn!(error = %e, "couldn't upload a copied image");
                return;
            }
        },
    };
    let guard = state.sync.lock().await;
    let Some(rt) = guard.as_ref() else { return };
    let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    if clip::history(r.items())
        .first()
        .is_some_and(|newest| clip::same_copy(newest, &entry))
    {
        return;
    }
    let mut all = r.items().to_vec();
    all.push(entry.clone());
    let mut edits = vec![entry];
    edits.extend(clip::prune(&all, now));
    r.edit(edits);
    if let Err(e) = r.save() {
        warn!(error = %e, "couldn't save the replica");
    }
    rt.wake.notify_one();
    state.clip.tidy(r.items());
    state.touch();
}

async fn upload(state: &State, img: &Image) -> Result<String, String> {
    let blob = state
        .account
        .upload_blob(clip::BLOB_KIND, &img.png)
        .await
        .map_err(|e| e.to_string())?;
    state.clip.store(&blob, &img.png);
    Ok(blob)
}

/// An entry's content: its text, or its image from the cache or R2.
pub async fn content(state: &State, entry: &Item) -> Result<Content, String> {
    let Some(blob) = clip::blob(entry) else {
        return Ok(Content::Text(clip::text(entry).to_string()));
    };
    let png = match std::fs::read(state.clip.cached(blob)) {
        Ok(png) => png,
        Err(_) => {
            let png = state
                .account
                .download_blob(clip::BLOB_KIND, blob)
                .await
                .map_err(|e| e.to_string())?;
            state.clip.store(blob, &png);
            png
        }
    };
    let width = entry
        .value
        .get("width")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let height = entry
        .value
        .get("height")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    Ok(Content::Image(Image { png, width, height }))
}

/// Put fresh copies from other computers on this clipboard, each once and oldest first, so
/// they also land in the system's clipboard history.
pub fn deliver(state: &Arc<State>, items: &[Item]) {
    state.clip.tidy(items);
    if !clip::enabled(items) {
        return;
    }
    let after = state
        .clip
        .last_local
        .load(Ordering::Relaxed)
        .max(state.clip.delivered.load(Ordering::Relaxed));
    let entries: Vec<Item> = clip::to_deliver(items, &state.ctx.device_id, after, now_millis())
        .into_iter()
        .cloned()
        .collect();
    let Some(newest) = entries.last() else {
        return;
    };
    let at = clip::copied_at(newest);
    // Claim them before the (async) delivery, so a second sync doesn't put them twice.
    if state.clip.delivered.fetch_max(at, Ordering::Relaxed) >= at {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        for (n, entry) in entries.iter().enumerate() {
            if n > 0 {
                // Give clipboard managers a moment to record each one.
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            // Something was copied here meanwhile: keep it.
            if state.clip.last_local.load(Ordering::Relaxed) >= clip::copied_at(entry) {
                return;
            }
            let result = match content(&state, entry).await {
                Ok(c) => state.clip.set(c),
                Err(e) => Err(e),
            };
            if let Err(e) = result {
                debug!(error = %e, "couldn't deliver a copy");
            }
        }
    });
}

/// Synced items that the apply engine doesn't handle.
pub fn not_for_engine(item: &Item) -> bool {
    clip::is_clip(item) || item.id == clip::SETTING_ID
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_display_from_systemd() {
        let out = "HOME=/home/max\nWAYLAND_DISPLAY=wayland-0\nDISPLAY=:1\nXDG_RUNTIME_DIR='/run/user/1000'\nDBUS_SESSION_BUS_ADDRESS=\n";
        let got = session_vars(
            out,
            &[
                "WAYLAND_DISPLAY",
                "DISPLAY",
                "XDG_RUNTIME_DIR",
                "DBUS_SESSION_BUS_ADDRESS",
            ],
        );
        assert_eq!(
            got,
            [
                ("WAYLAND_DISPLAY".to_string(), "wayland-0".to_string()),
                ("DISPLAY".to_string(), ":1".to_string()),
                ("XDG_RUNTIME_DIR".to_string(), "/run/user/1000".to_string()),
            ]
        );
    }
}
