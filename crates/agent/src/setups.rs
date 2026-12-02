//! Public setup pages and Discover (ADR 0012).
//!
//! Publishing sends an unencrypted copy of only the parts of this computer's synced setup that
//! say nothing personal: catalog apps, Chrome extensions, light or dark mode, named OS
//! settings, Steam games and command-line tools from cargo or npm. Files, app settings, saves,
//! SSH keys, fonts and paths never leave. The API checks the same list again.
//!
//! Trying a setup fetches it, checks each item again here (the page is someone else's data),
//! shows a dry run and adds the items the person keeps to this computer only. Each change is
//! in the Timeline and can be undone.

use std::sync::Arc;

use serde_json::{json, Map, Value};
use slipstra_apply::appliers::dev_tool::valid_name;
use slipstra_core::{Category, Hlc, Item, Scope};

use crate::State;

/// Where to find setups when this computer hasn't signed in.
fn api(state: &State) -> slipstra_account::api::Api {
    let url = state
        .account
        .api_url()
        .or_else(|| std::env::var("SLIPSTRA_API_URL").ok())
        .unwrap_or_else(|| "http://127.0.0.1:8787".into());
    slipstra_account::api::Api::new(&url)
}

/// A setup id from an id or a page link (`https://…/s/<id>`).
pub fn setup_id(input: &str) -> Option<String> {
    let input = input.trim();
    let input = input.split(['?', '#']).next().unwrap_or(input);
    let input = input.trim_end_matches('/');
    let id = input.rsplit('/').next().unwrap_or(input);
    let ok = id.len() == 12
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'9').contains(&b));
    ok.then(|| id.to_string())
}

fn slug_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn text_ok(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= 100
}

fn str_of<'a>(v: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// The kinds of item a setup page may carry, checked the same way when publishing and when
/// trying: the id, the category and every field of the value.
fn public_value(id: &str, category: Category, value: &Map<String, Value>) -> Option<Value> {
    let only = |keys: &[&str]| value.keys().all(|k| keys.contains(&k.as_str()));
    if let Some(app) = id.strip_prefix("app:") {
        return (category == Category::App && slug_ok(app) && value.is_empty()).then(|| json!({}));
    }
    if let Some(ext) = id.strip_prefix("extension:chrome:") {
        let name = str_of(value, "name")?;
        let ok = category == Category::Extension
            && slipstra_scan::share::is_extension_id(ext)
            && str_of(value, "browser") == Some("chrome")
            && text_ok(name)
            && only(&["browser", "name"]);
        return ok.then(|| json!({ "browser": "chrome", "name": name.trim() }));
    }
    if id == "look:dark-mode" {
        let dark = value.get("dark")?.as_bool()?;
        return (category == Category::Look && only(&["dark"])).then(|| json!({ "dark": dark }));
    }
    if let Some(setting) = id.strip_prefix(slipstra_scan::settings::PREFIX) {
        let on = value.get("on")?.as_bool()?;
        return (category == Category::Setting && slug_ok(setting) && only(&["on"]))
            .then(|| json!({ "on": on }));
    }
    if let Some(app_id) = id.strip_prefix("steam:") {
        let n = value.get("appId")?.as_u64()?;
        let name = str_of(value, "name")?;
        let ok = category == Category::App
            && app_id.len() <= 10
            && app_id.parse::<u64>().ok() == Some(n)
            && text_ok(name)
            && only(&["appId", "name"]);
        return ok.then(|| json!({ "appId": n, "name": name.trim() }));
    }
    if let Some(rest) = id.strip_prefix("tool:") {
        let (manager, name) = rest.split_once(':')?;
        let ok = category == Category::Dev
            && matches!(manager, "cargo" | "npm")
            && str_of(value, "manager") == Some(manager)
            && str_of(value, "name") == Some(name)
            && valid_name(manager, name)
            && only(&["manager", "name"]);
        return ok.then(|| json!({ "manager": manager, "name": name }));
    }
    None
}

/// What the person sees for an item on the page.
fn label(
    item: &Item,
    catalog: &std::collections::BTreeMap<String, slipstra_catalog::CatalogApp>,
) -> String {
    let v = &item.value;
    if let Some(app) = item.id.strip_prefix("app:") {
        return catalog
            .get(app)
            .map_or_else(|| app.to_string(), |a| a.name.clone());
    }
    if item.id == "look:dark-mode" {
        return "Light or dark mode".into();
    }
    if item.category == Category::Setting {
        if let Some(s) = slipstra_scan::settings::find(&item.id) {
            return s.label.into();
        }
    }
    str_of(v, "name").unwrap_or(&item.id).trim().to_string()
}

/// The public copy of the synced items this computer uses: one entry per item, in the order
/// the page lists them.
pub fn public_items(items: &[Item], ctx: &slipstra_core::layers::DeviceContext) -> Vec<Value> {
    let catalog = slipstra_catalog::builtin();
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for item in slipstra_core::layers::effective(items, ctx) {
        if item.deleted || !seen.insert(item.id.clone()) {
            continue;
        }
        let Some(value) = public_value(&item.id, item.category, &item.value) else {
            continue;
        };
        let label = label(item, &catalog);
        if !text_ok(&label) {
            continue;
        }
        out.push(json!({
            "id": item.id,
            "category": item.category,
            "label": label.trim(),
            "value": value,
        }));
    }
    out
}

/// An item from someone's setup page, for this computer only. `None` for anything that isn't
/// one of the public kinds, whatever the page says.
pub fn local_item(public: &Value, device_id: &str) -> Option<Item> {
    let id = public.get("id")?.as_str()?;
    let category: Category = serde_json::from_value(public.get("category")?.clone()).ok()?;
    let value = public_value(id, category, public.get("value")?.as_object()?)?;
    let Value::Object(value) = value else {
        return None;
    };
    Some(Item {
        id: id.to_string(),
        category,
        scope: Scope::Device {
            device_id: device_id.to_string(),
        },
        // Stamped when it's recorded.
        version: Hlc {
            millis: 0,
            counter: 0,
            node: "local".into(),
        },
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value,
    })
}

async fn synced(state: &Arc<State>) -> Result<Vec<Item>, String> {
    let guard = state.sync.lock().await;
    let rt = guard
        .as_ref()
        .ok_or("sign in and approve this computer to publish a setup")?;
    let r = rt.replica.lock().unwrap_or_else(|p| p.into_inner());
    Ok(r.items().to_vec())
}

/// What publishing would share, before anything is sent.
pub async fn preview(state: &Arc<State>) -> Result<Value, String> {
    let items = synced(state).await?;
    Ok(json!({ "items": public_items(&items, &state.ctx) }))
}

/// Publish a setup page, leaving out `skip` item ids. Answers `{ id, url }`.
pub async fn publish(
    state: &Arc<State>,
    title: &str,
    description: &str,
    skip: &[String],
) -> Result<Value, String> {
    let items: Vec<Value> = public_items(&synced(state).await?, &state.ctx)
        .into_iter()
        .filter(|i| !skip.iter().any(|s| i["id"] == s.as_str()))
        .collect();
    if items.is_empty() {
        return Err("there's nothing to share: sync some apps or settings first".into());
    }
    let body = json!({ "title": title, "description": description, "items": items });
    state
        .account
        .publish_setup(&body)
        .await
        .map_err(|e| e.to_string())
}

pub async fn mine(state: &Arc<State>) -> Result<Value, String> {
    state.account.my_setups().await.map_err(|e| e.to_string())
}

pub async fn unpublish(state: &Arc<State>, id: &str) -> Result<(), String> {
    let id = setup_id(id).ok_or("that isn't a setup link or id")?;
    state
        .account
        .delete_setup(&id)
        .await
        .map_err(|e| e.to_string())
}

pub async fn discover(state: &Arc<State>, query: &str) -> Result<Value, String> {
    api(state).discover(query).await.map_err(|e| e.to_string())
}

/// A setup and what trying it would change here, without changing anything.
pub async fn show(state: &Arc<State>, link: &str) -> Result<Value, String> {
    let (mut setup, items) = fetch(state, link).await?;
    let s = state.clone();
    let steps = tokio::task::spawn_blocking(move || {
        let engine = s.engine.lock().unwrap_or_else(|p| p.into_inner());
        engine.plan(&with_current(&engine, items), &s.ctx)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    // Only the steps for this setup's items; the rest of the plan is what's here already.
    let ids: Vec<String> = setup["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| i["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let steps: Vec<_> = steps
        .into_iter()
        .filter(|s| ids.contains(&s.item_id))
        .collect();
    setup["steps"] = serde_json::to_value(steps).unwrap_or_default();
    Ok(setup)
}

/// Bring a setup to this computer, leaving out `skip` item ids. When signed in, the items join
/// the synced profile for this computer only; otherwise they're applied here directly.
pub async fn try_setup(state: &Arc<State>, link: &str, skip: &[String]) -> Result<Value, String> {
    let (_, mut items) = fetch(state, link).await?;
    items.retain(|i| !skip.contains(&i.id));
    if items.is_empty() {
        return Err("nothing left to bring over".into());
    }
    let signed_in = state.sync.lock().await.is_some();
    if signed_in {
        crate::sync::edit(state, items).await?;
        return Ok(Value::Null);
    }
    let s = state.clone();
    let entry = tokio::task::spawn_blocking(move || {
        let engine = s.engine.lock().unwrap_or_else(|p| p.into_inner());
        let opts = slipstra_apply::ApplyOptions {
            keep_going: true,
            progress: None,
        };
        engine.apply_with(&with_current(&engine, items), &s.ctx, "setup", &opts)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    serde_json::to_value(entry).map_err(|e| e.to_string())
}

/// What's applied here now plus `extra`, so a plan or apply only adds.
fn with_current(engine: &slipstra_apply::Engine, extra: Vec<Item>) -> Vec<Item> {
    let mut all: Vec<Item> = engine.timeline().applied().unwrap_or_default();
    all.retain(|i| !extra.iter().any(|e| e.id == i.id));
    all.extend(extra);
    all
}

async fn fetch(state: &Arc<State>, link: &str) -> Result<(Value, Vec<Item>), String> {
    let id = setup_id(link).ok_or("that isn't a setup link or id")?;
    let mut setup = api(state).setup(&id).await.map_err(|e| e.to_string())?;
    let mut kept = Vec::new();
    let mut items = Vec::new();
    for public in setup["items"].as_array().cloned().unwrap_or_default() {
        if let Some(item) = local_item(&public, &state.ctx.device_id) {
            if !items.iter().any(|i: &Item| i.id == item.id) {
                items.push(item);
                kept.push(public);
            }
        }
    }
    setup["items"] = Value::Array(kept);
    Ok((setup, items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ids_and_links() {
        assert_eq!(setup_id("abcdefghjk23").as_deref(), Some("abcdefghjk23"));
        assert_eq!(
            setup_id("https://api.slipstra.app/s/abcdefghjk23/?x=1").as_deref(),
            Some("abcdefghjk23")
        );
        assert_eq!(
            setup_id("https://api.slipstra.app/s/abcdefghjk23").as_deref(),
            Some("abcdefghjk23")
        );
        assert_eq!(setup_id("../../v1/x"), None);
        assert_eq!(setup_id("ABCDEFGHJK23"), None);
    }

    #[test]
    fn only_public_kinds_come_in() {
        let ok = [
            json!({"id": "app:firefox", "category": "app", "label": "Firefox", "value": {}}),
            json!({"id": "look:dark-mode", "category": "look", "label": "x", "value": {"dark": true}}),
            json!({"id": "tool:cargo:ripgrep", "category": "dev", "label": "rg",
                   "value": {"manager": "cargo", "name": "ripgrep"}}),
            json!({"id": "steam:413150", "category": "app", "label": "G",
                   "value": {"appId": 413150, "name": "G"}}),
        ];
        for v in ok {
            let item = local_item(&v, "dev1").unwrap();
            assert_eq!(
                item.scope,
                Scope::Device {
                    device_id: "dev1".into()
                }
            );
        }
        let bad = [
            json!({"id": "ssh_key:id_ed25519", "category": "dev", "label": "k", "value": {}}),
            json!({"id": "file:.bashrc", "category": "file", "label": "f", "value": {"content": "x"}}),
            json!({"id": "app:firefox", "category": "app", "label": "F", "value": {"localPath": "/x"}}),
            json!({"id": "app:firefox", "category": "dev", "label": "F", "value": {}}),
            json!({"id": "tool:npm:-g", "category": "dev", "label": "x",
                   "value": {"manager": "npm", "name": "-g"}}),
            json!({"id": "tool:cargo:a", "category": "dev", "label": "x",
                   "value": {"manager": "cargo", "name": "b"}}),
            json!({"id": "steam:1", "category": "app", "label": "G", "value": {"appId": 2, "name": "G"}}),
        ];
        for v in bad {
            assert!(local_item(&v, "dev1").is_none(), "{v}");
        }
    }
}
