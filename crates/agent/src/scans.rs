//! The last scan of this computer, kept so My Setup opens at once.
//!
//! A full scan runs dozens of commands and takes seconds. The app gets the last one right
//! away; when it's older than [`FRESH`] a new scan runs in the background, and the app is
//! told to reload only if something changed.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slipstra_scan::ScanReport;

use crate::State;

/// How long a scan counts as current.
const FRESH: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Cache {
    last: Mutex<Option<(Instant, Arc<ScanReport>)>>,
    /// Held while a scan runs, so two requests don't start two scans.
    running: tokio::sync::Mutex<()>,
}

impl Cache {
    fn last(&self) -> Option<(Instant, Arc<ScanReport>)> {
        self.last.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

/// The latest scan: the kept one at once (refreshed in the background when it's old), or
/// a new one the first time.
pub async fn get(state: &Arc<State>) -> Result<Arc<ScanReport>, String> {
    match state.scans.last() {
        Some((at, report)) => {
            if at.elapsed() > FRESH {
                let s = state.clone();
                tokio::spawn(async move {
                    let _ = refresh(&s).await;
                });
            }
            Ok(report)
        }
        None => refresh(state).await,
    }
}

/// Scan now, unless a scan that started after this call already finished.
pub async fn refresh(state: &Arc<State>) -> Result<Arc<ScanReport>, String> {
    let asked = Instant::now();
    let _one = state.scans.running.lock().await;
    if let Some((at, report)) = state.scans.last() {
        if at >= asked {
            return Ok(report);
        }
    }
    let report = Arc::new(
        tokio::task::spawn_blocking(slipstra_scan::scan)
            .await
            .map_err(|e| e.to_string())?,
    );
    let before = state.scans.last();
    *state.scans.last.lock().unwrap_or_else(|p| p.into_inner()) =
        Some((Instant::now(), report.clone()));
    if let Some((_, old)) = before {
        if serde_json::to_value(&*old).ok() != serde_json::to_value(&*report).ok() {
            state.touch();
        }
    }
    Ok(report)
}
