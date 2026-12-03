//! Move: a new or reinstalled computer becomes the person's setup in one go.
//!
//! When a computer that has nothing applied yet first receives the synced profile, it doesn't
//! apply it straight away. It waits in **review**: the app shows everything that would come
//! over (a dry run, with what can't happen here and why), the person unticks what they don't
//! want here and picks a replacement for apps with no match on this system. Starting the Move
//! applies the rest with progress, carrying on past a step that fails, so one app that won't
//! install doesn't undo the rest. After that the computer syncs as usual.
//!
//! The state is kept in `move.json` in the data folder: `review` or `done`. A computer that
//! already has things applied, or whose first change came from the person here, is `done`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use slipstra_apply::{ApplyOptions, PlannedStep};
use slipstra_core::{Category, Item, Scope};
use tracing::{info, warn};

use crate::State;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Review,
    Done,
}

/// How far a running Move has got.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub current: String,
    /// The Timeline entry of the finished Move.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("move.json")
}

pub fn stage(data_dir: &Path) -> Option<Stage> {
    let text = std::fs::read_to_string(file(data_dir)).ok()?;
    serde_json::from_str::<Value>(&text)
        .ok()?
        .get("stage")
        .and_then(|s| serde_json::from_value(s.clone()).ok())
}

pub fn set_stage(data_dir: &Path, stage: Stage) {
    let text = json!({ "stage": stage }).to_string();
    if let Err(e) = std::fs::write(file(data_dir), text) {
        warn!(error = %e, "couldn't save the Move state");
    }
}

/// Whether an apply from `source` should wait for the person's review. Decides the stage the
/// first time it's asked.
pub fn holds(state: &State, items: &[Item], source: &str) -> bool {
    if source == "move" {
        return false;
    }
    match stage(&state.data_dir) {
        Some(Stage::Done) => false,
        Some(Stage::Review) => true,
        None => {
            let nothing_here = {
                let engine = state.engine.lock().unwrap_or_else(|p| p.into_inner());
                engine
                    .timeline()
                    .applied()
                    .map(|a| a.is_empty())
                    .unwrap_or(false)
            };
            let brings_something = !slipstra_core::layers::effective(items, &state.ctx).is_empty();
            let review = source == "sync" && nothing_here && brings_something;
            set_stage(
                &state.data_dir,
                if review { Stage::Review } else { Stage::Done },
            );
            if review {
                info!("a new computer: waiting for the person to review the Move");
            }
            review
        }
    }
}

/// Items the engine applies: not clipboard history or conflict records.
fn for_engine(items: Vec<Item>) -> Vec<Item> {
    items
        .into_iter()
        .filter(|i| {
            !crate::clipboard::not_for_engine(i) && !slipstra_core::conflict::is_conflict(i)
        })
        .collect()
}

async fn synced_items(state: &Arc<State>) -> Result<Vec<Item>, String> {
    let guard = state.sync.lock().await;
    let rt = guard
        .as_ref()
        .ok_or("sign in and approve this computer to sync")?;
    let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    Ok(for_engine(r.items().to_vec()))
}

/// What the Move page shows: the stage, the dry run, the progress of a running Move and the
/// catalog apps that can be picked instead of an app with no match here.
pub async fn overview(state: &Arc<State>) -> Result<Value, String> {
    let stage = stage(&state.data_dir);
    let progress = state
        .moving
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let steps: Vec<PlannedStep> = match synced_items(state).await {
        Ok(items) if stage == Some(Stage::Review) && !progress.running => {
            // Files download first, so the dry run shows what will really happen.
            crate::files::prefetch(state, &items).await;
            let s = state.clone();
            tokio::task::spawn_blocking(move || {
                let engine = s.engine.lock().unwrap_or_else(|p| p.into_inner());
                engine.plan(&items, &s.ctx)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?
        }
        _ => vec![],
    };
    let catalog = slipstra_catalog::current();
    let packages = slipstra_apply::appliers::package::Packages::new(
        state.ctx.os,
        Arc::new(slipstra_apply::shell::System),
        catalog.clone(),
    )
    .with_data_dir(Some(state.data_dir.clone()));
    let choices: Vec<Value> = catalog
        .values()
        .filter(|a| a.installable_on(state.ctx.os))
        .map(|a| json!({ "id": a.id, "name": a.name }))
        .collect();
    let steps: Vec<Value> = steps
        .into_iter()
        .map(|s| {
            let mut v = serde_json::to_value(&s).unwrap_or_default();
            // A generated match the person hasn't checked: they say whether it's right.
            let check = s
                .skip
                .as_ref()
                .and_then(|_| packages.unchecked(&app_item(&s.item_id)?));
            // Apps with no match here can be swapped for one the person picks.
            let swappable = s.item_id.starts_with("app:") && s.skip.is_some() && check.is_none();
            v["canChoose"] = swappable.into();
            if let Some(c) = check {
                let app = catalog.get(&c.app_id);
                v["check"] = json!({
                    "app": c.app_id,
                    "name": c.app_name,
                    "manager": c.manager.key(),
                    "managerLabel": c.manager.label(),
                    "package": c.package,
                    "confidence": app.and_then(|a| a.confidence.get(c.manager.key())),
                    "homepage": app.and_then(|a| a.homepage.as_deref()),
                });
            }
            v
        })
        .collect();
    Ok(json!({
        "stage": stage,
        "progress": progress,
        "steps": steps,
        "choices": choices,
    }))
}

/// An app item, enough to look its app up in the catalog.
fn app_item(id: &str) -> Option<Item> {
    id.starts_with("app:").then(|| Item {
        id: id.to_string(),
        category: Category::App,
        scope: Scope::Everywhere,
        version: slipstra_core::Hlc {
            millis: 0,
            counter: 0,
            node: "local".into(),
        },
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value: Default::default(),
    })
}

/// The person says a generated match is right: remember it on this computer, so the app
/// installs. Only a package the catalog really lists for that app can be confirmed.
pub fn confirm_match(state: &State, app: &str, manager: &str, package: &str) -> Result<(), String> {
    let catalog = slipstra_catalog::current();
    let listed = catalog
        .get(app)
        .is_some_and(|a| a.package_list().contains(&(manager, package)));
    if !listed {
        return Err(format!(
            "{package} isn't a {manager} package of {app} in the catalog"
        ));
    }
    slipstra_catalog::remote::confirm(&state.data_dir, app, manager, package)
        .map_err(|e| e.to_string())?;
    // The engine reads checked matches when it plans, so nothing else needs to change.
    Ok(())
}

/// One app swapped for another on this computer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub item_id: String,
    pub app_id: String,
}

/// Start the Move: keep `skip` off this computer, install each choice instead of its app,
/// then apply everything else in the background.
pub async fn start(
    state: Arc<State>,
    skip: Vec<String>,
    choose: Vec<Choice>,
) -> Result<(), String> {
    if stage(&state.data_dir) != Some(Stage::Review) {
        return Err("this computer isn't waiting for a Move".into());
    }
    {
        let mut p = state.moving.lock().unwrap_or_else(|p| p.into_inner());
        if p.running {
            return Err("the Move is already running".into());
        }
        *p = Progress {
            running: true,
            ..Progress::default()
        };
    }
    let result = prepare(&state, &skip, &choose).await;
    if let Err(e) = result {
        state
            .moving
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .running = false;
        return Err(e);
    }
    tokio::spawn(run(state));
    Ok(())
}

async fn prepare(state: &Arc<State>, skip: &[String], choose: &[Choice]) -> Result<(), String> {
    let catalog = slipstra_catalog::current();
    let mut skipped: Vec<String> = skip.to_vec();
    let mut added = Vec::new();
    for c in choose {
        let app = catalog
            .get(&c.app_id)
            .filter(|a| a.installable_on(state.ctx.os))
            .ok_or_else(|| format!("{} can't be installed here", c.app_id))?;
        skipped.push(c.item_id.clone());
        added.push(Item {
            id: format!("app:{}", app.id),
            category: Category::App,
            scope: Scope::Device {
                device_id: state.ctx.device_id.clone(),
            },
            // Stamped when it's recorded.
            version: slipstra_core::Hlc {
                millis: 0,
                counter: 0,
                node: "local".into(),
            },
            base: None,
            deleted: false,
            excluded_on: vec![],
            children: None,
            value: Default::default(),
        });
    }
    if !skipped.is_empty() {
        crate::sync::overrides(state, &skipped, true).await?;
    }
    if !added.is_empty() {
        crate::sync::record(state, added).await?;
    }
    Ok(())
}

async fn run(state: Arc<State>) {
    let items = match synced_items(&state).await {
        Ok(i) => i,
        Err(e) => {
            warn!(error = %e, "the Move couldn't start");
            state
                .moving
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .running = false;
            return;
        }
    };
    crate::files::prefetch(&state, &items).await;
    let s = state.clone();
    let joined = tokio::task::spawn_blocking(move || {
        let progress = |done: usize, total: usize, current: &str| {
            let mut p = s.moving.lock().unwrap_or_else(|p| p.into_inner());
            p.done = done;
            p.total = total;
            p.current = current.to_string();
            drop(p);
            s.touch();
        };
        let opts = ApplyOptions {
            keep_going: true,
            progress: Some(&progress),
        };
        let engine = s.engine.lock().unwrap_or_else(|p| p.into_inner());
        engine.apply_with(&items, &s.ctx, "move", &opts)
    })
    .await;
    let entry_id = match joined {
        Ok(Ok(entry)) => {
            info!(entry = %entry.id, steps = entry.steps.len(), "Move finished");
            Some(entry.id)
        }
        Ok(Err(e)) => {
            warn!(error = %e, "the Move failed");
            None
        }
        Err(e) => {
            warn!(error = %e, "the Move task failed");
            None
        }
    };
    crate::brief::started(&state.data_dir, entry_id.clone());
    set_stage(&state.data_dir, Stage::Done);
    let mut p = state.moving.lock().unwrap_or_else(|p| p.into_inner());
    p.running = false;
    p.entry_id = entry_id;
    drop(p);
    state.touch();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_round_trips() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(stage(d.path()), None);
        set_stage(d.path(), Stage::Review);
        assert_eq!(stage(d.path()), Some(Stage::Review));
        set_stage(d.path(), Stage::Done);
        assert_eq!(stage(d.path()), Some(Stage::Done));
    }
}
