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

const POLL: Duration = Duration::from_millis(700);

pub struct Handle {
    tx: Mutex<Sender<Content>>,
    rx: Mutex<Option<Receiver<Content>>>,
    /// Whether this computer's clipboard could be opened.
    pub available: AtomicBool,
    /// When something was last copied here.
    last_local: AtomicU64,
    /// The last entry from another computer put on this clipboard.
    delivered: Mutex<String>,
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
            delivered: Mutex::new(String::new()),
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
                        rt.block_on(record(&state, copied.content));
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

/// Put a fresh copy from another computer on this clipboard, once.
pub fn deliver(state: &Arc<State>, items: &[Item]) {
    state.clip.tidy(items);
    if !clip::enabled(items) {
        return;
    }
    let last = state.clip.last_local.load(Ordering::Relaxed);
    let Some(entry) = clip::to_deliver(items, &state.ctx.device_id, last, now_millis()) else {
        return;
    };
    {
        let mut delivered = state
            .clip
            .delivered
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if *delivered == entry.id {
            return;
        }
        *delivered = entry.id.clone();
    }
    let entry = entry.clone();
    let state = state.clone();
    tokio::spawn(async move {
        let result = match content(&state, &entry).await {
            Ok(c) => state.clip.set(c),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            debug!(error = %e, "couldn't deliver a copy");
        }
    });
}

/// Synced items that the apply engine doesn't handle.
pub fn not_for_engine(item: &Item) -> bool {
    clip::is_clip(item) || item.id == clip::SETTING_ID
}
