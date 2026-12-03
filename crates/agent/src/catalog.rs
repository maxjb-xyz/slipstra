//! Keeps the generated app catalog current: a few minutes after start and then every six
//! hours, download it from the API this computer signed in to, check its signature, keep
//! it, and switch the engine to it. Any failure keeps the catalog already in use.

use std::sync::Arc;
use std::time::Duration;

use tracing::{info, warn};

use crate::State;

const FIRST: Duration = Duration::from_secs(90);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY: Duration = Duration::from_secs(30 * 60);

pub fn spawn(state: Arc<State>) {
    let Some(key) = slipstra_catalog::remote::signing_key() else {
        info!("no catalog signing key in this build: the built-in app catalog only");
        return;
    };
    tokio::spawn(async move {
        let mut etag: Option<String> = None;
        tokio::time::sleep(FIRST).await;
        loop {
            let wait = match refresh(&state, &key, &mut etag).await {
                Ok(()) => EVERY,
                Err(e) => {
                    warn!(error = %e, "couldn't update the app catalog");
                    RETRY
                }
            };
            tokio::time::sleep(wait).await;
        }
    });
}

async fn refresh(
    state: &Arc<State>,
    key: &[u8; 32],
    etag: &mut Option<String>,
) -> Result<(), String> {
    if state.account.state().ok().flatten().is_none() {
        return Ok(()); // Not signed in: no API to ask yet.
    }
    let Some(got) = state
        .account
        .app_catalog(etag.as_deref())
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(()); // Unchanged, or none published yet.
    };
    let generated =
        slipstra_catalog::remote::accept(&state.data_dir, &got.bytes, &got.signature, key)
            .map_err(|e| e.to_string())?;
    *etag = got.etag;
    slipstra_catalog::remote::install(&generated);
    let s = state.clone();
    tokio::task::spawn_blocking(move || {
        let appliers = slipstra_apply::local_appliers(s.ctx.os, &s.data_dir);
        s.engine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_appliers(appliers);
    })
    .await
    .map_err(|e| e.to_string())?;
    info!(
        generated_at = %generated.generated_at,
        apps = generated.apps.len(),
        "app catalog updated"
    );
    Ok(())
}
