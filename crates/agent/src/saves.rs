//! Game saves change while people play, so the agent looks at each synced save folder now and
//! then and sends it again when it changed here.
//!
//! A change is only sent from a computer that has applied the item before. When another
//! computer's newer save is still waiting here (the game was open), the one made here wins as
//! the newest, and the other is kept as a conflict so the person can pick it instead.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use slipstra_apply::appliers::game_save::{pack, save_dir, sha256_hex, PREFIX};
use slipstra_core::layers::effective;
use slipstra_core::{Category, Item};
use tracing::{info, warn};

use crate::State;

const EVERY: Duration = Duration::from_secs(60);

pub fn spawn(state: Arc<State>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            if !state.draining() {
                check(&state).await;
            }
        }
    });
}

async fn check(state: &Arc<State>) {
    let items = {
        let guard = state.sync.lock().await;
        let Some(rt) = guard.as_ref() else { return };
        let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
        r.items().to_vec()
    };
    let saves: Vec<Item> = effective(&items, &state.ctx)
        .into_iter()
        .filter(|i| i.category == Category::GameSave && i.id.starts_with(PREFIX))
        .cloned()
        .collect();
    if saves.is_empty() {
        return;
    }
    let applied = {
        let engine = state.engine.lock().unwrap_or_else(|p| p.into_inner());
        engine.timeline().applied().unwrap_or_default()
    };
    let games = slipstra_catalog::games::builtin();
    let Some(home) = slipstra_apply::paths::home() else {
        return;
    };
    for item in saves {
        let Some(game) = item
            .value
            .get("game")
            .and_then(Value::as_str)
            .and_then(|g| games.get(g))
        else {
            continue;
        };
        let Some(had) = applied
            .iter()
            .find(|a| a.id == item.id && a.scope == item.scope)
        else {
            continue;
        };
        let Some(dir) = save_dir(game, state.ctx.os, &home).filter(|d| d.is_dir()) else {
            continue;
        };
        let packed = {
            let dir = dir.clone();
            tokio::task::spawn_blocking(move || pack(&dir)).await
        };
        let bytes = match packed {
            Ok(Ok(b)) => b,
            Ok(Err(e)) => {
                warn!(item = %item.id, error = %e, "couldn't read the saves");
                continue;
            }
            Err(_) => continue,
        };
        let sha = sha256_hex(&bytes);
        if item.value.get("sha256").and_then(Value::as_str) == Some(sha.as_str()) {
            continue;
        }
        let mut changed = item.clone();
        changed.value.clear();
        changed.value.insert("game".into(), game.id.clone().into());
        changed
            .value
            .insert("localDir".into(), dir.to_string_lossy().into_owned().into());
        // Another computer's newer save hasn't been applied here yet.
        let unseen = (had.version != item.version).then_some(item);
        info!(item = %changed.id, "saves changed here; sending them");
        if let Err(e) = crate::sync::edit_with(state, vec![changed], false, unseen).await {
            warn!(error = %e, "couldn't send the changed saves");
        }
    }
}
