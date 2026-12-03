//! Synced files bigger than the sync log should carry: their content goes to R2 as encrypted
//! chunks, and other computers download the chunks before applying. See
//! `slipstra_apply::appliers::file`.

use std::collections::BTreeSet;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::Value;
use slipstra_apply::appliers::file::{
    chunk_ids, valid_chunk_id, BLOB_KIND, CHUNK_SIZE, INLINE_MAX, MAX_SNAPSHOT,
};
use slipstra_core::layers::effective;
use slipstra_core::{Category, Item};
use tracing::{info, warn};

use crate::State;

/// Items whose value carries a file's content: files, app settings files, fonts, game saves
/// browser bookmarks and the wallpaper.
fn is_file(item: &Item) -> bool {
    let placed = matches!(
        item.category,
        Category::File | Category::AppConfig | Category::Dev
    ) && item.value.get("path").is_some();
    placed
        || matches!(
            item.category,
            Category::Font | Category::AppConfig | Category::GameSave
        )
        || item
            .id
            .starts_with(slipstra_apply::appliers::bookmarks::PREFIX)
        || item
            .id
            .starts_with(slipstra_apply::appliers::ssh_key::PREFIX)
        || item.id == slipstra_apply::appliers::desktop::WALLPAPER_ID
}

/// Turn `localPath` (a file on this computer, as Share offers it) into the file's content,
/// so big files aren't read until someone picks them.
fn read_local(item: &mut Item) -> Result<(), String> {
    if let Some(dir) = item.value.remove("localDir") {
        let dir = dir.as_str().ok_or("localDir isn't text")?.to_string();
        let bytes = slipstra_apply::appliers::game_save::pack(std::path::Path::new(&dir))
            .map_err(|e| format!("{dir}: {e}"))?;
        item.value.insert(
            "sha256".into(),
            slipstra_apply::appliers::game_save::sha256_hex(&bytes).into(),
        );
        item.value.insert(
            "contentBase64".into(),
            base64::engine::general_purpose::STANDARD
                .encode(bytes)
                .into(),
        );
        return Ok(());
    }
    let Some(path) = item.value.remove("localPath") else {
        return Ok(());
    };
    let path = path.as_str().ok_or("localPath isn't text")?.to_string();
    let meta = std::fs::metadata(&path).map_err(|e| format!("{path}: {e}"))?;
    if meta.len() > MAX_SNAPSHOT {
        return Err(format!("{} is over 8 MB, which doesn't sync yet", item.id));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    let text = (item.category != Category::Font)
        .then(|| String::from_utf8(bytes.clone()).ok())
        .flatten();
    // SSH keys are copied byte for byte.
    let home = slipstra_apply::paths::home()
        .filter(|_| {
            !item
                .id
                .starts_with(slipstra_apply::appliers::ssh_key::PREFIX)
        })
        .map(|h| h.to_string_lossy().into_owned());
    let text = text.map(|t| {
        match home
            .as_deref()
            .and_then(|h| slipstra_core::template::make(&t, h))
        {
            Some(templated) => {
                item.value.insert("template".into(), true.into());
                templated
            }
            None => t,
        }
    });
    match text {
        Some(t) => item.value.insert("content".into(), t.into()),
        None => item.value.insert(
            "contentBase64".into(),
            base64::engine::general_purpose::STANDARD
                .encode(bytes)
                .into(),
        ),
    };
    Ok(())
}

/// Move big or binary file contents out of edited items: upload them as chunks and keep only
/// the chunk ids. `contentBase64` is accepted for binary files, and `localPath` for a file
/// on this computer.
pub async fn externalize(state: &Arc<State>, items: Vec<Item>) -> Result<Vec<Item>, String> {
    let dir = slipstra_apply::chunk_dir(&state.data_dir);
    let mut out = Vec::with_capacity(items.len());
    for mut item in items {
        if !item.deleted && item.value.contains_key("folderPath") {
            pack_folder(state, &mut item).await?;
            out.push(item);
            continue;
        }
        if item.deleted || !is_file(&item) {
            out.push(item);
            continue;
        }
        read_local(&mut item)?;
        let bytes = match (
            item.value.get("content").and_then(Value::as_str),
            item.value.get("contentBase64").and_then(Value::as_str),
        ) {
            (Some(text), _) if text.len() <= INLINE_MAX => {
                out.push(item);
                continue;
            }
            (Some(text), _) => text.as_bytes().to_vec(),
            (None, Some(b64)) => base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| format!("{}: bad base64: {e}", item.id))?,
            (None, None) => {
                out.push(item);
                continue;
            }
        };
        if bytes.len() as u64 > MAX_SNAPSHOT {
            return Err(format!("{} is over 8 MB, which doesn't sync yet", item.id));
        }
        let mut ids = Vec::new();
        for chunk in bytes.chunks(CHUNK_SIZE) {
            let id = state
                .account
                .upload_blob(BLOB_KIND, chunk)
                .await
                .map_err(|e| format!("uploading {}: {e}", item.id))?;
            let _ = std::fs::create_dir_all(&dir);
            if let Err(e) = std::fs::write(dir.join(&id), chunk) {
                warn!(error = %e, "couldn't keep a file chunk");
            }
            ids.push(Value::String(id));
        }
        item.value.remove("content");
        item.value.remove("contentBase64");
        item.value.insert("chunks".into(), Value::Array(ids));
        item.value.insert("bytes".into(), bytes.len().into());
        info!(item = %item.id, bytes = bytes.len(), "file content stored as chunks");
        out.push(item);
    }
    Ok(out)
}

/// Download the chunks this computer's files need, and drop the ones nothing uses anymore.
pub async fn prefetch(state: &Arc<State>, items: &[Item]) {
    let dir = slipstra_apply::chunk_dir(&state.data_dir);
    let folder = |i: &Item| i.id.starts_with(slipstra_apply::appliers::folder::PREFIX);
    // A folder's chunks are kept only until its files are written here.
    let folder_needs: Vec<String> = effective(items, &state.ctx)
        .into_iter()
        .filter(|i| folder(i))
        .flat_map(|i| folder_needs(state, i))
        .collect();
    let live: BTreeSet<&str> = items
        .iter()
        .filter(|i| !i.deleted && !folder(i))
        .flat_map(chunk_ids)
        .chain(folder_needs.iter().map(String::as_str))
        .collect();
    let needed: BTreeSet<&str> = effective(items, &state.ctx)
        .into_iter()
        .filter(|i| !folder(i))
        .flat_map(chunk_ids)
        .chain(folder_needs.iter().map(String::as_str))
        .filter(|id| valid_chunk_id(id))
        .collect();
    for id in needed {
        let path = dir.join(id);
        if path.exists() {
            continue;
        }
        match state.account.download_blob(BLOB_KIND, id).await {
            Ok(bytes) => {
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = std::fs::write(&path, bytes) {
                    warn!(error = %e, "couldn't save a file chunk");
                }
            }
            Err(e) => warn!(error = %e, chunk = id, "couldn't download a file chunk"),
        }
    }
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for f in entries.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if !live.contains(name.as_str()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

// ---- Folders ------------------------------------------------------------------------------

/// A shared folder is refused past these, so one pick can't fill the account.
const FOLDER_MAX_FILES: usize = 2000;
const FOLDER_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// Folders inside a picked folder that are rebuilt by tools rather than written by people.
const FOLDER_SKIP: &[&str] = &["node_modules", "target", "__pycache__", "build", "dist"];
/// How often the computer that shares a folder looks for changes in it.
const FOLDER_RESCAN: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The files of a folder to share: relative paths with `/`, skipping hidden files, links
/// and tool folders. Errors when it's over the limits.
pub fn walk_folder(root: &std::path::Path) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    let mut out = Vec::new();
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if !FOLDER_SKIP.contains(&name.as_str()) {
                    stack.push(e.path());
                }
                continue;
            }
            let path = e.path();
            let rel = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            total += e.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((rel, path));
            if out.len() > FOLDER_MAX_FILES {
                return Err(format!(
                    "{} has more than {FOLDER_MAX_FILES} files, which is more than a folder can sync",
                    root.display()
                ));
            }
            if total > FOLDER_MAX_BYTES {
                return Err(format!(
                    "{} is over 512 MB, which is more than a folder can sync",
                    root.display()
                ));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Chunk ids already uploaded, by the content's SHA-256, so a rescan only uploads changes.
fn folder_cache_path(state: &State) -> std::path::PathBuf {
    state.data_dir.join("folder-chunks.json")
}

/// Turn `folderPath` (a folder on this computer) into the list of its files, uploading
/// what's new.
async fn pack_folder(state: &Arc<State>, item: &mut Item) -> Result<(), String> {
    use slipstra_apply::appliers::game_save::sha256_hex;
    let Some(path) = item.value.remove("folderPath") else {
        return Ok(());
    };
    let root = std::path::PathBuf::from(path.as_str().ok_or("folderPath isn't text")?);
    let walked = {
        let root = root.clone();
        tokio::task::spawn_blocking(move || walk_folder(&root))
            .await
            .map_err(|e| e.to_string())??
    };
    let cache_path = folder_cache_path(state);
    let mut cache: std::collections::BTreeMap<String, Vec<String>> = std::fs::read(&cache_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut files = Vec::with_capacity(walked.len());
    for (rel, path) in walked {
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let sha = sha256_hex(&bytes);
        let ids = match cache.get(&sha) {
            Some(ids) => ids.clone(),
            None => {
                let mut ids = Vec::new();
                for chunk in bytes.chunks(CHUNK_SIZE) {
                    ids.push(
                        state
                            .account
                            .upload_blob(BLOB_KIND, chunk)
                            .await
                            .map_err(|e| format!("uploading {rel}: {e}"))?,
                    );
                }
                cache.insert(sha.clone(), ids.clone());
                ids
            }
        };
        files.push(serde_json::json!({
            "rel": rel, "bytes": bytes.len(), "sha256": sha, "chunks": ids,
        }));
    }
    let _ = std::fs::write(&cache_path, serde_json::to_vec(&cache).unwrap_or_default());
    info!(item = %item.id, files = files.len(), "folder shared");
    item.value.insert("files".into(), Value::Array(files));
    item.value
        .insert("source".into(), state.ctx.device_id.clone().into());
    item.value
        .insert("from".into(), crate::clipboard::host_name().into());
    Ok(())
}

/// Whether this computer is where a folder item comes from.
pub fn is_own_folder(state: &State, item: &Item) -> bool {
    item.id
        .starts_with(slipstra_apply::appliers::folder::PREFIX)
        && item.value.get("source").and_then(Value::as_str) == Some(state.ctx.device_id.as_str())
}

/// The folder on this computer a folder item is about.
fn folder_root(item: &Item) -> Option<std::path::PathBuf> {
    let path = item.value.get("path")?.as_str()?.strip_prefix("~/")?;
    Some(slipstra_apply::paths::home()?.join(path))
}

/// Chunks a folder item still needs here: files the source has that aren't here as they are
/// there. The source itself needs none.
fn folder_needs(state: &State, item: &Item) -> Vec<String> {
    use slipstra_apply::appliers::folder::{files, valid_rel};
    use slipstra_apply::appliers::game_save::sha256_hex;
    if is_own_folder(state, item) {
        return vec![];
    }
    let Some(root) = folder_root(item) else {
        return vec![];
    };
    files(item)
        .into_iter()
        .filter(|f| valid_rel(&f.rel))
        .filter(|f| {
            std::fs::read(root.join(&f.rel))
                .map(|b| sha256_hex(&b) != f.sha256)
                .unwrap_or(true)
        })
        .flat_map(|f| f.chunks)
        .collect()
}

/// On the computer a folder comes from, look for changes in it now and then and send the
/// new list of files.
pub fn spawn_folder_rescan(state: Arc<State>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(FOLDER_RESCAN).await;
            rescan_folders(&state).await;
        }
    });
}

async fn rescan_folders(state: &Arc<State>) {
    let own: Vec<Item> = match state.sync.lock().await.as_ref() {
        Some(rt) => rt
            .replica
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .items()
            .iter()
            .filter(|i| !i.deleted && is_own_folder(state, i))
            .cloned()
            .collect(),
        None => return,
    };
    for item in own {
        let Some(root) = folder_root(&item) else {
            continue;
        };
        let mut fresh = item.clone();
        fresh.value.insert(
            "folderPath".into(),
            root.to_string_lossy().into_owned().into(),
        );
        if let Err(e) = pack_folder(state, &mut fresh).await {
            warn!(item = %item.id, error = %e, "couldn't look at a shared folder");
            continue;
        }
        if fresh.value.get("files") != item.value.get("files") {
            if let Err(e) = crate::sync::sync_from_here(state, vec![fresh]).await {
                warn!(item = %item.id, error = %e, "couldn't send a folder's changes");
            }
        }
    }
}
