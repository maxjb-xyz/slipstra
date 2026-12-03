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
    let live: BTreeSet<&str> = items
        .iter()
        .filter(|i| !i.deleted)
        .flat_map(chunk_ids)
        .collect();
    let needed: BTreeSet<&str> = effective(items, &state.ctx)
        .into_iter()
        .flat_map(chunk_ids)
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
