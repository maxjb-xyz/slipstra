//! Starts and stops the sync client as the account changes, and applies synced items.

use std::sync::{Arc, Mutex};

use slipstra_core::Item;
use slipstra_ipc::SyncState;
use slipstra_sync::{Config, Replica, Status};
use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::State;

pub struct Runtime {
    account_id: String,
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

/// Apply the effective profile for this computer through the engine (snapshots, Timeline).
pub async fn apply(state: Arc<State>, items: Vec<Item>, source: &'static str) {
    let joined = tokio::task::spawn_blocking(move || {
        let engine = state.engine.lock().unwrap_or_else(|p| p.into_inner());
        engine.apply(&items, &state.ctx, source)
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

/// Make the running sync match the account: start it once this computer holds the vault,
/// stop it when signed out or switched to another account.
pub async fn reconcile(state: &Arc<State>) {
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
        .is_some_and(|r| r.account_id == acct.account_id)
    {
        return;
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
            tokio::spawn(apply(state.clone(), items, "sync"));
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
    info!(account = %acct.account_id, "sync started");
    *slot = Some(Runtime {
        account_id: acct.account_id.clone(),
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
