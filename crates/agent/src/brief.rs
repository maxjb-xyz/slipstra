//! The post-Move brief: what the person still has to do on this computer after a Move.
//!
//! Sign-ins never travel (they'd be the most valuable thing to steal), so apps that need the
//! person's account are listed with a button that opens them. The brief also lists steps
//! that failed (sync tries them again), a reminder to sign out and back in when settings
//! that only take effect then were changed, and, at any time, the default browser when this
//! computer needs the person to confirm it (macOS and Windows).
//!
//! `brief.json` in the data folder keeps the Move's Timeline entry and what the person has
//! marked done. Everything else is worked out when it's asked for.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use slipstra_apply::appliers::default_browser::DefaultBrowser;
use slipstra_apply::{Entry, Outcome};
use slipstra_core::Os;
use slipstra_scan::default_browser::ITEM_ID as BROWSER_ITEM;

use crate::State;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    /// The Move's Timeline entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    /// Items the person marked done.
    #[serde(default)]
    pub done: Vec<String>,
    /// The person closed the Move's list.
    #[serde(default)]
    pub dismissed: bool,
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join("brief.json")
}

pub fn load(data_dir: &Path) -> Saved {
    std::fs::read(file(data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save(data_dir: &Path, saved: &Saved) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?;
    std::fs::write(file(data_dir), text).map_err(|e| e.to_string())
}

/// A Move finished: start its brief.
pub fn started(data_dir: &Path, entry: Option<String>) {
    let saved = Saved {
        entry,
        ..Saved::default()
    };
    if let Err(e) = save(data_dir, &saved) {
        tracing::warn!(error = %e, "couldn't save the Move's brief");
    }
}

/// One thing to do.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    /// `sign_in`, `default_browser`, `failed` or `sign_out`.
    pub kind: &'static str,
    pub title: String,
    pub detail: String,
    /// The item it's about, for its icon (`app:discord`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// The button's label, when there's something Slipstra can open for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    pub done: bool,
}

/// What came of the Move: the tasks its steps leave for the person.
pub fn from_move(
    os: Os,
    entry: &Entry,
    catalog: &std::collections::BTreeMap<String, slipstra_catalog::CatalogApp>,
) -> Vec<Task> {
    let mut tasks = Vec::new();
    let mut needs_sign_out = false;
    for step in &entry.steps {
        let id = &step.item.id;
        match &step.outcome {
            Outcome::Done => {
                if let Some(app) = id.strip_prefix("app:").and_then(|a| catalog.get(a)) {
                    if let Some(what) = &app.sign_in {
                        tasks.push(Task {
                            id: format!("sign_in:{}", app.id),
                            kind: "sign_in",
                            title: app.name.clone(),
                            detail: what.clone(),
                            item_id: Some(id.clone()),
                            action: Some("Open".into()),
                            done: false,
                        });
                    }
                }
                if os != Os::Linux && (id.starts_with("setting:") || id.starts_with("look:")) {
                    needs_sign_out = true;
                }
            }
            Outcome::Failed { error } => tasks.push(Task {
                id: format!("failed:{id}"),
                kind: "failed",
                title: format!("Couldn't {}", step.description),
                detail: format!(
                    "Slipstra tries again on the next sync. {}",
                    first_line(error)
                ),
                item_id: Some(id.clone()),
                action: None,
                done: false,
            }),
            _ => {}
        }
    }
    if needs_sign_out {
        tasks.push(Task {
            id: "sign_out".into(),
            kind: "sign_out",
            title: "Sign out and back in".into(),
            detail: "Some settings, like the touchpad and the clock, only take effect after you sign out of this computer and back in.".into(),
            item_id: None,
            action: None,
            done: false,
        });
    }
    tasks
}

fn first_line(s: &str) -> &str {
    let line = s.lines().next().unwrap_or("").trim();
    if line.len() > 160 {
        let mut end = 160;
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        &line[..end]
    } else {
        line
    }
}

/// The default browser, when this computer needs the person to confirm it.
fn browser_task(state: &State, applied: &[slipstra_core::Item]) -> Option<Task> {
    if state.ctx.os == Os::Linux {
        return None;
    }
    let item = applied.iter().find(|i| i.id == BROWSER_ITEM)?;
    let wanted = slipstra_scan::default_browser::find(item.value.get("browser")?.as_str()?)?;
    let applier = default_browser(state);
    if !applier.installed(wanted) || applier.current().map(|b| b.key) == Some(wanted.key) {
        return None;
    }
    let (detail, action) = match state.ctx.os {
        Os::Macos => (
            "Your other computers open links in it. macOS asks you to confirm the change.",
            "Set as default",
        ),
        _ => (
            "Your other computers open links in it. Windows lets you change this in Settings.",
            "Open Settings",
        ),
    };
    Some(Task {
        id: format!("default_browser:{}", wanted.key),
        kind: "default_browser",
        title: format!("Make {} your default browser", wanted.name),
        detail: detail.into(),
        item_id: wanted.app.map(|a| format!("app:{a}")),
        action: Some(action.into()),
        done: false,
    })
}

fn default_browser(state: &State) -> DefaultBrowser {
    DefaultBrowser::new(
        state.ctx.os,
        Arc::new(slipstra_apply::shell::System),
        slipstra_apply::paths::home().unwrap_or_default(),
    )
}

/// Everything on the list, each marked done or not.
pub fn tasks(state: &State) -> Vec<Task> {
    let saved = load(&state.data_dir);
    let (entry, applied) = {
        let engine = state.engine.lock().unwrap_or_else(|p| p.into_inner());
        let t = engine.timeline();
        let entry = saved
            .entry
            .as_deref()
            .filter(|_| !saved.dismissed)
            .and_then(|id| t.get(id).ok());
        (entry, t.applied().unwrap_or_default())
    };
    let mut out = match entry {
        Some(e) => from_move(state.ctx.os, &e, &slipstra_catalog::builtin()),
        None => vec![],
    };
    out.extend(browser_task(state, &applied));
    for t in &mut out {
        t.done = saved.done.contains(&t.id);
    }
    out
}

pub async fn overview(state: &Arc<State>) -> Value {
    let s = state.clone();
    let tasks = tokio::task::spawn_blocking(move || tasks(&s))
        .await
        .unwrap_or_default();
    let open = tasks.iter().filter(|t| !t.done).count();
    json!({ "tasks": tasks, "open": open })
}

/// The task's button: open the app, or bring up the default browser prompt.
pub async fn act(state: &Arc<State>, id: &str) -> Result<(), String> {
    let os = state.ctx.os;
    if let Some(app) = id.strip_prefix("sign_in:") {
        let catalog = slipstra_catalog::builtin();
        let app = catalog
            .get(app)
            .ok_or_else(|| format!("{app} isn't in the app catalog"))?
            .clone();
        return tokio::task::spawn_blocking(move || crate::launch::open(os, &app))
            .await
            .map_err(|e| e.to_string())?;
    }
    if let Some(key) = id.strip_prefix("default_browser:") {
        let b = slipstra_scan::default_browser::find(key)
            .ok_or_else(|| format!("Slipstra doesn't know the browser {key}"))?;
        let s = state.clone();
        return tokio::task::spawn_blocking(move || {
            default_browser(&s).ask(b).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?;
    }
    Err(format!("nothing to open for {id}"))
}

/// Mark a task done (or not), or with no id close the Move's list.
pub fn mark(state: &State, id: Option<&str>, done: bool) -> Result<(), String> {
    let mut saved = load(&state.data_dir);
    match id {
        Some(id) => {
            saved.done.retain(|d| d != id);
            if done {
                saved.done.push(id.to_string());
            }
        }
        None => {
            saved.dismissed = true;
            for t in tasks(state) {
                if !saved.done.contains(&t.id) {
                    saved.done.push(t.id);
                }
            }
        }
    }
    save(&state.data_dir, &saved)?;
    state.touch();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slipstra_apply::{EntryKind, StepRecord};
    use slipstra_core::plan::Action;
    use slipstra_core::{Category, Item, Scope};

    fn step(id: &str, outcome: Outcome) -> StepRecord {
        StepRecord {
            item: Item {
                id: id.into(),
                category: Category::App,
                scope: Scope::Everywhere,
                version: "1764615600000-0000-a".parse().unwrap(),
                base: None,
                deleted: false,
                excluded_on: vec![],
                children: None,
                value: Default::default(),
            },
            action: Action::Add,
            description: format!("install {id}"),
            applier: None,
            before: Value::Null,
            outcome,
        }
    }

    #[test]
    fn lists_sign_ins_failures_and_sign_out() {
        let entry = Entry::new(
            1,
            EntryKind::Applied,
            "move",
            vec![
                step("app:discord", Outcome::Done),
                step("app:vscode", Outcome::Done),
                step(
                    "app:slack",
                    Outcome::Failed {
                        error: "winget failed\nmore".into(),
                    },
                ),
                step("app:spotify", Outcome::Skipped { reason: "x".into() }),
                step("setting:clock-24h", Outcome::Done),
            ],
            vec![],
            None,
        );
        let catalog = slipstra_catalog::builtin();
        let tasks = from_move(Os::Windows, &entry, &catalog);
        let ids: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["sign_in:discord", "failed:app:slack", "sign_out"]);
        assert_eq!(tasks[0].title, "Discord");
        assert_eq!(tasks[0].action.as_deref(), Some("Open"));
        assert_eq!(
            tasks[1].detail,
            "Slipstra tries again on the next sync. winget failed"
        );
        // Linux settings take effect straight away.
        let linux = from_move(Os::Linux, &entry, &catalog);
        assert!(!linux.iter().any(|t| t.id == "sign_out"));
    }

    #[test]
    fn saved_round_trips() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path()), Saved::default());
        started(d.path(), Some("e1".into()));
        assert_eq!(load(d.path()).entry.as_deref(), Some("e1"));
    }
}
