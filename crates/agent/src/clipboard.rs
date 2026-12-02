//! Clipboard history: a thread watches the clipboard and records copies in the synced
//! profile while clipboard sync is on; fresh copies from other computers go on this
//! clipboard. The rules live in `slipstra_clipboard`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slipstra_clipboard as clip;
use slipstra_core::Item;
use slipstra_sync::replica::now_millis;
use tracing::{debug, info, warn};

use crate::State;

const POLL: Duration = Duration::from_millis(700);

pub struct Handle {
    tx: Mutex<Sender<String>>,
    rx: Mutex<Option<Receiver<String>>>,
    /// Whether this computer's clipboard could be opened.
    pub available: AtomicBool,
    /// When something was last copied here.
    last_local: AtomicU64,
    /// The last entry from another computer put on this clipboard.
    delivered: Mutex<String>,
    name: String,
}

impl Handle {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            tx: Mutex::new(tx),
            rx: Mutex::new(Some(rx)),
            available: AtomicBool::new(false),
            last_local: AtomicU64::new(0),
            delivered: Mutex::new(String::new()),
            name: host_name(),
        }
    }

    /// Put text on this computer's clipboard.
    pub fn set(&self, text: &str) -> Result<(), String> {
        if !self.available.load(Ordering::Relaxed) {
            return Err("this computer's clipboard isn't available to Slipstra".into());
        }
        self.tx
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .send(text.to_string())
            .map_err(|_| "the clipboard watcher stopped".to_string())
    }
}

fn host_name() -> String {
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

/// Start the watcher thread. Without a clipboard (a server, no display) it logs and stops.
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
            let mut board = match clip::system() {
                Ok(b) => b,
                Err(e) => {
                    info!(error = %e, "clipboard history unavailable on this computer");
                    return;
                }
            };
            state.clip.available.store(true, Ordering::Relaxed);
            loop {
                match rx.recv_timeout(POLL) {
                    Ok(text) => {
                        if let Err(e) = board.set(&text) {
                            warn!(error = %e, "couldn't set the clipboard");
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                match board.changed() {
                    Ok(Some(copied)) if clip::keep(&copied) => {
                        rt.block_on(record(&state, copied.text));
                    }
                    Ok(Some(_)) => debug!("left a copy out of clipboard history"),
                    Ok(None) => {}
                    Err(e) => debug!(error = %e, "couldn't read the clipboard"),
                }
            }
        });
    if let Err(e) = started {
        warn!(error = %e, "couldn't start the clipboard watcher");
    }
}

/// Record a copy made here, and prune the history.
async fn record(state: &Arc<State>, text: String) {
    let guard = state.sync.lock().await;
    let Some(rt) = guard.as_ref() else { return };
    let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    if !clip::enabled(r.items()) {
        return;
    }
    let now = now_millis();
    state.clip.last_local.store(now, Ordering::Relaxed);
    if clip::history(r.items())
        .first()
        .is_some_and(|newest| clip::text(newest) == text)
    {
        return;
    }
    let entry = clip::entry(&text, &state.ctx.device_id, &state.clip.name, now);
    let mut all = r.items().to_vec();
    all.push(entry.clone());
    let mut edits = vec![entry];
    edits.extend(clip::prune(&all, now));
    r.edit(edits);
    if let Err(e) = r.save() {
        warn!(error = %e, "couldn't save the replica");
    }
    rt.wake.notify_one();
}

/// Put a fresh copy from another computer on this clipboard, once.
pub fn deliver(state: &State, items: &[Item]) {
    if !clip::enabled(items) {
        return;
    }
    let last = state.clip.last_local.load(Ordering::Relaxed);
    let Some(entry) = clip::to_deliver(items, &state.ctx.device_id, last, now_millis()) else {
        return;
    };
    let mut delivered = state
        .clip
        .delivered
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if *delivered == entry.id {
        return;
    }
    *delivered = entry.id.clone();
    if let Err(e) = state.clip.set(clip::text(entry)) {
        debug!(error = %e, "couldn't deliver a copy");
    }
}

/// Synced items that the apply engine doesn't handle.
pub fn not_for_engine(item: &Item) -> bool {
    clip::is_clip(item) || item.id == clip::SETTING_ID
}
