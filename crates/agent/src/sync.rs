//! Starts and stops the sync client as the account changes, and applies synced items.

use std::sync::{Arc, Mutex};

use slipstra_apply::{Entry, Outcome};
use slipstra_core::conflict;
use slipstra_core::layers::{keep_override, skip_override};
use slipstra_core::{Item, Scope};
use slipstra_ipc::SyncState;
use slipstra_sync::{Config, Replica, Status};
use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::State;

pub struct Runtime {
    account_id: String,
    /// The profile key's epoch the sync runs with; a new one restarts it.
    vault_epoch: u32,
    task: JoinHandle<()>,
    pub replica: Arc<Mutex<Replica>>,
    pub wake: Arc<Notify>,
    pub status: watch::Receiver<Status>,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Edits made on this computer: move file contents out, stamp and keep them, push, and apply.
/// `settles` says whether these settle conflicts on the same items (the person picked them).
/// `unseen` is a version from another computer that these replace without having seen it:
/// it's kept as a conflict.
pub async fn edit_with(
    state: &Arc<State>,
    items: Vec<Item>,
    settles: bool,
    unseen: Option<Item>,
) -> Result<(), String> {
    edit_inner(state, items, settles, unseen, false).await
}

async fn edit_inner(
    state: &Arc<State>,
    items: Vec<Item>,
    settles: bool,
    unseen: Option<Item>,
    from_here: bool,
) -> Result<(), String> {
    let items = crate::files::externalize(state, items).await?;
    let guard = state.sync.lock().await;
    let Some(rt) = guard.as_ref() else {
        return Err("sign in and approve this computer to sync".into());
    };
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let all = {
        let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
        let refs: Vec<_> = items
            .iter()
            .map(|i| (i.id.clone(), i.scope.clone()))
            .collect();
        let stamped = r.edit(items);
        if settles {
            r.settle(&refs);
        }
        if let (Some(lost), Some(won)) = (unseen, stamped.first()) {
            let record = conflict::record(
                &lost,
                &won.version,
                &state.ctx.device_id,
                slipstra_sync::replica::now_millis(),
            );
            if r.find(&record.id, &record.scope).is_none() {
                r.edit(vec![record]);
            }
        }
        r.save().map_err(|e| e.to_string())?;
        r.items().to_vec()
    };
    rt.wake.notify_one();
    drop(guard);
    if from_here {
        // These are here already: record them and stop. Nothing runs on this computer,
        // so turning a switch on never sets off installs of anything else in the profile.
        let s = state.clone();
        return tokio::task::spawn_blocking(move || {
            let engine = s.engine.lock().unwrap_or_else(|p| p.into_inner());
            engine.adopt(&all, &s.ctx, &ids).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    apply(state.clone(), all, "desktop").await;
    Ok(())
}

/// The person started or stopped syncing things found on this computer: they're here
/// already, so they're sent to the other computers without being applied here again (which
/// would, say, try to reinstall an app with a package manager this computer doesn't have).
/// Nothing else in the profile is applied either; the sync loop does that.
pub async fn sync_from_here(state: &Arc<State>, items: Vec<Item>) -> Result<(), String> {
    edit_inner(state, items, true, None, true).await
}

/// Edits the person made: they settle any conflict on the same items.
pub async fn edit(state: &Arc<State>, items: Vec<Item>) -> Result<(), String> {
    edit_with(state, items, true, None).await
}

/// Apply the effective profile for this computer through the engine (snapshots, Timeline).
pub async fn apply(state: Arc<State>, mut items: Vec<Item>, source: &'static str) {
    if state.draining() {
        return;
    }
    crate::clipboard::deliver(&state, &items);
    items.retain(|i| !crate::clipboard::not_for_engine(i) && !conflict::is_conflict(i));
    // What the agent recorded as installed here is checked against the system at start;
    // apply nothing on the strength of the record before that.
    let _ = state
        .installed_checked
        .subscribe()
        .wait_for(|checked| *checked)
        .await;
    if crate::moving::holds(&state, &items, source).await {
        return;
    }
    crate::files::prefetch(&state, &items).await;
    let joined = tokio::task::spawn_blocking(move || {
        let engine = state.engine.lock().unwrap_or_else(|p| p.into_inner());
        // One item that fails here (an app that won't install) is put back on its own and
        // tried again next time; it doesn't hold up everything else.
        let opts = slipstra_apply::ApplyOptions {
            keep_going: true,
            progress: None,
        };
        engine.apply_with(&items, &state.ctx, source, &opts)
    })
    .await;
    match joined {
        Ok(Ok(entry)) if !entry.steps.is_empty() => {
            info!(entry = %entry.id, steps = entry.steps.len(), source, "applied synced profile")
        }
        Ok(Ok(_)) => {}
        Ok(Err(e)) => warn!(error = %e, "applying synced profile failed"),
        Err(e) => warn!(error = %e, "apply task failed"),
    }
}

/// Keep this computer as it is for these items (pinned at what's applied here, or kept
/// off if they aren't here), or sync them here again; then apply the result.
pub async fn skip(state: Arc<State>, item_ids: &[String], skip: bool) -> Result<(), String> {
    let all = overrides(&state, item_ids, skip).await?;
    apply(state, all, "desktop").await;
    Ok(())
}

/// The overrides behind [`skip`], recorded and pushed but not applied. Returns every item.
pub async fn overrides(
    state: &Arc<State>,
    item_ids: &[String],
    skip: bool,
) -> Result<Vec<Item>, String> {
    let applied = state.timeline.applied().map_err(|e| e.to_string())?;
    let guard = state.sync.lock().await;
    let rt = guard
        .as_ref()
        .ok_or("sign in and approve this computer to sync")?;
    let all = {
        let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
        let mut edits = Vec::new();
        for id in item_ids {
            let shared = r
                .items()
                .iter()
                .filter(|i| i.id == *id)
                .min_by_key(|i| matches!(i.scope, Scope::Device { .. }))
                .ok_or_else(|| format!("{id} isn't synced"))?;
            let device = &state.ctx.device_id;
            // Keep what's here now; only an item that isn't here is skipped outright.
            edits.push(match applied.iter().find(|i| i.id == *id) {
                Some(here) if skip => keep_override(here, device),
                _ => skip_override(shared, device, skip),
            });
        }
        r.edit(edits);
        r.save().map_err(|e| e.to_string())?;
        r.items().to_vec()
    };
    rt.wake.notify_one();
    Ok(all)
}

/// Record items made on this computer and push them, without applying.
pub async fn record(state: &Arc<State>, items: Vec<Item>) -> Result<(), String> {
    let guard = state.sync.lock().await;
    let rt = guard
        .as_ref()
        .ok_or("sign in and approve this computer to sync")?;
    {
        let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
        r.edit(items);
        r.save().map_err(|e| e.to_string())?;
    }
    rt.wake.notify_one();
    Ok(())
}

/// After an undo, keep this computer as it is now: items the undo put back are pinned here
/// at their earlier value, and items it took away are skipped here. Without this, the next
/// synced change would re-apply what was just undone.
pub async fn keep_after_undo(state: &Arc<State>, undo: &Entry) {
    let ids: Vec<&str> = undo
        .steps
        .iter()
        .filter(|s| s.outcome == Outcome::Restored)
        .map(|s| s.item.id.as_str())
        .collect();
    if ids.is_empty() {
        return;
    }
    let applied = {
        match state.timeline.applied() {
            Ok(a) => a,
            Err(e) => {
                warn!(error = %e, "couldn't read the applied state after undo");
                return;
            }
        }
    };
    let guard = state.sync.lock().await;
    let Some(rt) = guard.as_ref() else { return };
    let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    let device = &state.ctx.device_id;
    let edits: Vec<Item> = ids
        .into_iter()
        .filter_map(|id| {
            let shared = r.items().iter().find(|i| i.id == id)?;
            Some(match applied.iter().find(|i| i.id == id) {
                Some(before) => keep_override(before, device),
                None => skip_override(shared, device, true),
            })
        })
        .collect();
    if edits.is_empty() {
        return;
    }
    info!(
        items = edits.len(),
        "keeping this computer as it is after undo"
    );
    r.edit(edits);
    if let Err(e) = r.save() {
        warn!(error = %e, "couldn't save the replica");
    }
    rt.wake.notify_one();
}

/// Open conflicts, newest first, each with its record id and the item as it is now.
pub async fn conflicts(state: &State) -> serde_json::Value {
    let guard = state.sync.lock().await;
    let Some(rt) = guard.as_ref() else {
        return serde_json::Value::Array(vec![]);
    };
    let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    let list: Vec<serde_json::Value> = conflict::open(r.items())
        .into_iter()
        .map(|(record, c)| {
            let current = r
                .items()
                .iter()
                .find(|i| i.id == c.item_id && i.scope == c.scope);
            let mut v = serde_json::to_value(&c).unwrap_or_default();
            v["id"] = record.id.clone().into();
            v["current"] = serde_json::to_value(current).unwrap_or_default();
            v
        })
        .collect();
    serde_json::Value::Array(list)
}

/// Settle a conflict everywhere; putting the other version back applies it here too.
pub async fn resolve(state: Arc<State>, id: &str, use_other: bool) -> Result<(), String> {
    let guard = state.sync.lock().await;
    let rt = guard
        .as_ref()
        .ok_or("sign in and approve this computer to sync")?;
    let all = {
        let mut r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
        r.resolve(id, use_other)?;
        r.save().map_err(|e| e.to_string())?;
        r.items().to_vec()
    };
    rt.wake.notify_one();
    drop(guard);
    if use_other {
        apply(state, all, "desktop").await;
    }
    Ok(())
}

/// Make the running sync match the account: start it once this computer holds the vault,
/// stop it when signed out or switched to another account.
pub async fn reconcile(state: &Arc<State>) {
    if state.draining() {
        return;
    }
    let account = state.account.state().ok().flatten();
    let mut slot = state.sync.lock().await;
    let ready = account
        .as_ref()
        .filter(|a| a.status == "approved" && a.has_vault);
    let Some(acct) = ready else {
        if slot.take().is_some() {
            info!("sync stopped");
        }
        return;
    };
    if slot
        .as_ref()
        .is_some_and(|r| r.account_id == acct.account_id && r.vault_epoch == acct.vault_epoch)
    {
        return;
    }
    // Stop the old run first, so only one connection pushes at a time.
    if slot.take().is_some() {
        info!("sync restarting with a new profile key");
    }
    let (vault, token) = match (state.account.vault(), state.account.token()) {
        (Ok(Some(v)), Ok(Some(t))) => (v, t),
        _ => return,
    };
    let dir = state.data_dir.join("sync").join(&acct.account_id);
    let replica = match Replica::open(&dir, &acct.device_id) {
        Ok(r) => Arc::new(Mutex::new(r)),
        Err(e) => {
            warn!(error = %e, "couldn't open the sync replica");
            return;
        }
    };
    let wake = Arc::new(Notify::new());
    let (tx, rx) = watch::channel(Status::default());
    let on_change = {
        let state = state.clone();
        Arc::new(move |items: Vec<Item>| {
            let state = state.clone();
            tokio::spawn(async move {
                // Tell the app as soon as something arrives, and again once it's applied.
                state.touch();
                apply(state.clone(), items, "sync").await;
                state.touch();
            });
        })
    };
    let task = tokio::spawn(slipstra_sync::run(
        Config {
            api_url: acct.api_url.clone(),
            token,
        },
        vault,
        replica.clone(),
        on_change,
        wake.clone(),
        tx,
    ));
    // Pass sync status changes (connected, pending) on to the app.
    {
        let state = state.clone();
        let mut rx = rx.clone();
        tokio::spawn(async move {
            // Only what the app shows: connected or not, and how many changes wait to go.
            // The time of the last sync changes on every heartbeat and isn't worth a reload.
            let shown = |s: &Status| (s.connected, s.pending, s.last_error.clone());
            let mut last = shown(&rx.borrow());
            while rx.changed().await.is_ok() {
                let now = shown(&rx.borrow_and_update());
                if now != last {
                    last = now;
                    state.touch();
                }
            }
        });
    }
    info!(account = %acct.account_id, "sync started");
    *slot = Some(Runtime {
        account_id: acct.account_id.clone(),
        vault_epoch: acct.vault_epoch,
        task,
        replica,
        wake,
        status: rx,
    });
}

/// What the tray shows.
pub async fn tray_state(state: &State) -> SyncState {
    match state.sync.lock().await.as_ref() {
        Some(rt) => {
            let s = rt.status.borrow();
            match (s.connected, s.pending) {
                (true, 0) => SyncState::InSync,
                (true, _) => SyncState::Syncing,
                (false, _) => SyncState::Paused,
            }
        }
        None => match state.account.state() {
            Ok(Some(_)) => SyncState::Paused,
            _ => SyncState::SignedOut,
        },
    }
}
