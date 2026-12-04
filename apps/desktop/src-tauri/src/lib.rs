//! Desktop shell. The UI asks the background agent for data over the local API and falls back
//! to scanning in-process when the agent isn't running yet. Closing the window keeps the app in
//! the tray/menu bar, which shows the agent's status.

mod icons;
mod update;
mod window;

use std::time::Duration;

use slipstra_ipc::{Request, Response};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Manager, WindowEvent};

#[tauri::command]
async fn scan() -> Result<serde_json::Value, String> {
    if let Ok(Response::Scan { report }) = slipstra_ipc::call(&Request::Scan).await {
        return Ok(report);
    }
    let report = tauri::async_runtime::spawn_blocking(slipstra_scan::scan)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_value(report).map_err(|e| e.to_string())
}

/// Changes the agent has made, newest first. Needs the agent: the Timeline lives with it.
#[tauri::command]
async fn timeline() -> Result<serde_json::Value, String> {
    match slipstra_ipc::call(&Request::Timeline { limit: Some(100) }).await {
        Ok(Response::Timeline { entries }) => Ok(entries),
        Ok(Response::Error { message }) => Err(message),
        Ok(_) => Err("unexpected response from the agent".into()),
        Err(_) => Err("The agent isn't running, so the Timeline isn't available.".into()),
    }
}

#[tauri::command]
async fn undo(entry_id: String) -> Result<serde_json::Value, String> {
    let req = Request::Undo {
        entry_id: Some(entry_id),
    };
    match slipstra_ipc::call(&req).await {
        Ok(Response::Entry { entry }) => Ok(entry),
        Ok(Response::Error { message }) => Err(message),
        Ok(_) => Err("unexpected response from the agent".into()),
        Err(e) => Err(format!("The agent isn't reachable: {e}")),
    }
}

/// Send one request to the agent and turn agent errors into UI errors.
async fn ask(req: Request) -> Result<Response, String> {
    match slipstra_ipc::call(&req).await {
        Ok(Response::Error { message }) => Err(message),
        Ok(resp) => Ok(resp),
        Err(_) => Err("The Slipstra agent isn't running.".into()),
    }
}

/// Wait until the agent has something new to show (up to about 25 seconds), and return
/// its change counter for the next call.
#[tauri::command]
async fn wait_for_change(since: u64) -> Result<u64, String> {
    match ask(Request::WaitForChange { since }).await? {
        Response::Changed { seq } => Ok(seq),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Ask for a folder in the home folder and start syncing it. Returns its name, or None
/// when the person closed the picker.
#[tauri::command]
async fn add_folder(app: tauri::AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from)
        .ok_or("no home folder")?;
    let picked = app
        .dialog()
        .file()
        .set_title("Choose a folder to sync")
        .set_directory(&home)
        .blocking_pick_folder();
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let candidate = slipstra_scan::share::folder(&path, &home)?;
    let mut item = candidate.item;
    item.deleted = false;
    ask(Request::SyncFromHere { items: vec![item] }).await?;
    Ok(Some(candidate.label))
}

/// The Slipstra API: `SLIPSTRA_API_URL` when the app runs, else the one the build was made
/// for, else a local `wrangler dev`.
fn api_url() -> String {
    std::env::var("SLIPSTRA_API_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .or_else(|| option_env!("SLIPSTRA_API_URL").map(String::from))
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8787".into())
}

/// Slipstra's own version and whether an update is on its way.
/// Icons of the apps installed here, as data URLs keyed by catalog id.
#[tauri::command]
async fn app_icons(
    app: tauri::AppHandle,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || icons::app_icons(&cache))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn update_status(app: tauri::AppHandle) -> update::Report {
    app.state::<update::Updates>()
        .report(&app.package_info().version.to_string())
}

/// Look for an update now.
#[tauri::command]
async fn check_for_update(app: tauri::AppHandle) -> update::Report {
    update::check(&app, &api_url()).await;
    app.state::<update::Updates>()
        .report(&app.package_info().version.to_string())
}

/// Install the downloaded update and restart into it.
#[tauri::command]
fn restart_to_update(app: tauri::AppHandle) -> Result<(), String> {
    update::install_and_restart(&app)
}

#[tauri::command]
async fn account() -> Result<serde_json::Value, String> {
    match ask(Request::Account).await? {
        Response::Account { state } => Ok(state),
        _ => Err("unexpected response from the agent".into()),
    }
}

#[tauri::command]
async fn sign_in_start(email: String) -> Result<(), String> {
    ask(Request::SignInStart {
        api_url: api_url(),
        email,
    })
    .await
    .map(drop)
}

#[tauri::command]
async fn sign_in_finish(
    email: String,
    code: String,
    device_name: String,
) -> Result<serde_json::Value, String> {
    let req = Request::SignInFinish {
        api_url: api_url(),
        email,
        code,
        device_name,
    };
    match ask(req).await? {
        Response::SignedIn { result } => Ok(result),
        _ => Err("unexpected response from the agent".into()),
    }
}

#[tauri::command]
async fn devices() -> Result<serde_json::Value, String> {
    match ask(Request::Devices).await? {
        Response::Devices { devices } => Ok(devices),
        _ => Err("unexpected response from the agent".into()),
    }
}

#[tauri::command]
async fn approve_device(device_id: String, code: String) -> Result<(), String> {
    ask(Request::ApproveDevice { device_id, code })
        .await
        .map(drop)
}

#[tauri::command]
async fn revoke_device(device_id: String) -> Result<serde_json::Value, String> {
    match ask(Request::RevokeDevice { device_id }).await? {
        Response::Revoked { result } => Ok(result),
        _ => Err("unexpected response from the agent".into()),
    }
}

#[tauri::command]
async fn recover(code: String) -> Result<serde_json::Value, String> {
    match ask(Request::Recover { code }).await? {
        Response::Account { state } => Ok(state),
        _ => Err("unexpected response from the agent".into()),
    }
}

#[tauri::command]
async fn sign_out() -> Result<(), String> {
    ask(Request::SignOut).await.map(drop)
}

/// What on this computer can be synced, each marked if it's synced already.
#[tauri::command]
async fn share_candidates() -> Result<serde_json::Value, String> {
    match ask(Request::Share).await? {
        Response::Share { candidates } => Ok(candidates),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Start (`synced: true`) or stop syncing items found on this computer. They're here already,
/// so nothing is applied here; stopping never uninstalls anything.
#[tauri::command]
async fn set_synced(items: Vec<slipstra_core::Item>, synced: bool) -> Result<(), String> {
    let items = items
        .into_iter()
        .map(|mut i| {
            i.deleted = !synced;
            i
        })
        .collect();
    ask(Request::SyncFromHere { items }).await.map(drop)
}

/// The synced profile and this computer's id in device-scoped items.
#[tauri::command]
async fn synced_items() -> Result<serde_json::Value, String> {
    match ask(Request::SyncStatus).await? {
        Response::Sync {
            status,
            items,
            device_id,
        } => Ok(serde_json::json!({ "status": status, "items": items, "deviceId": device_id })),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Keep this computer as it is for these items (`skip: true`), or sync them here again.
#[tauri::command]
async fn skip_items(item_ids: Vec<String>, skip: bool) -> Result<(), String> {
    ask(Request::Skip { item_ids, skip }).await.map(drop)
}

/// Clipboard history, newest first, and whether clipboard sync is on.
#[tauri::command]
async fn clipboard() -> Result<serde_json::Value, String> {
    match ask(Request::Clipboard { limit: None }).await? {
        Response::Clipboard {
            enabled,
            available,
            entries,
        } => Ok(
            serde_json::json!({ "enabled": enabled, "available": available, "entries": entries }),
        ),
        _ => Err("unexpected response from the agent".into()),
    }
}

#[tauri::command]
async fn clipboard_sync(enabled: bool) -> Result<(), String> {
    ask(Request::ClipboardSync { enabled }).await.map(drop)
}

#[tauri::command]
async fn clipboard_copy(id: String) -> Result<(), String> {
    ask(Request::ClipboardCopy { id }).await.map(drop)
}

/// An image entry's picture as a data URL.
#[tauri::command]
async fn clipboard_image(id: String) -> Result<String, String> {
    match ask(Request::ClipboardImage { id }).await? {
        Response::Image { png_base64 } => Ok(format!("data:image/png;base64,{png_base64}")),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Delete entries on every computer; an empty list deletes them all.
#[tauri::command]
async fn clipboard_delete(ids: Vec<String>) -> Result<(), String> {
    ask(Request::ClipboardDelete { ids }).await.map(drop)
}

/// Changes two computers made at once, newest first.
#[tauri::command]
async fn conflicts() -> Result<serde_json::Value, String> {
    match ask(Request::Conflicts).await? {
        Response::Conflicts { conflicts } => Ok(conflicts),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Settle a conflict on every computer: keep the version in use, or use the other one.
#[tauri::command]
async fn resolve_conflict(id: String, use_other: bool) -> Result<(), String> {
    ask(Request::ResolveConflict { id, use_other })
        .await
        .map(drop)
}

/// App updates offered for catalog apps installed here.
#[tauri::command]
async fn app_updates() -> Result<serde_json::Value, String> {
    match ask(Request::Updates).await? {
        Response::Updates { updates } => Ok(updates),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Update one app safely; answers with its Timeline entry.
#[tauri::command]
async fn update_app(app: String) -> Result<serde_json::Value, String> {
    match ask(Request::UpdateApp { app }).await? {
        Response::Entry { entry } => Ok(entry),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// The Move of a new computer: `{ stage, progress, steps, choices }`.
#[tauri::command]
async fn move_overview() -> Result<serde_json::Value, String> {
    match ask(Request::Move).await? {
        Response::Move { overview } => Ok(overview),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// Start the Move, keeping `skip` off this computer and installing each choice
/// (`[item id, app id]`) instead of an app with no match here.
#[tauri::command]
async fn move_start(skip: Vec<String>, choose: Vec<(String, String)>) -> Result<(), String> {
    ask(Request::MoveStart { skip, choose }).await.map(drop)
}

/// What's left to do here after a Move: `{ tasks, open }`.
#[tauri::command]
async fn move_brief() -> Result<serde_json::Value, String> {
    match ask(Request::Brief).await? {
        Response::Brief { brief } => Ok(brief),
        _ => Err("unexpected response from the agent".into()),
    }
}

/// A brief task's button: open the app, or bring up the default browser prompt.
#[tauri::command]
async fn brief_act(id: String) -> Result<(), String> {
    ask(Request::BriefAct { id }).await.map(drop)
}

/// Mark a brief task done or not; with no id, close the Move's list.
#[tauri::command]
async fn brief_mark(id: Option<String>, done: bool) -> Result<(), String> {
    ask(Request::BriefMark { id, done }).await.map(drop)
}

/// The person checked a generated catalog match: install it on this computer.
#[tauri::command]
async fn confirm_match(app: String, manager: String, package: String) -> Result<(), String> {
    ask(Request::ConfirmMatch {
        app,
        manager,
        package,
    })
    .await
    .map(drop)
}

/// Whether the agent answers: `up`, `busy` (it took the connection but is slow to answer)
/// or `down` (nothing is listening). Only `down` means it isn't running; the app waits for
/// several of those in a row before it says so.
#[tauri::command]
async fn agent_alive() -> &'static str {
    match tokio::time::timeout(Duration::from_secs(4), slipstra_ipc::call(&Request::Ping)).await {
        Ok(Ok(_)) => "up",
        Ok(Err(_)) => "down",
        Err(_) => "busy",
    }
}

#[tauri::command]
async fn agent_status() -> String {
    status_text().await
}

async fn status_text() -> String {
    match slipstra_ipc::call(&Request::Status).await {
        Ok(Response::Status { sync, .. }) => match sync {
            slipstra_ipc::SyncState::InSync => "In sync".into(),
            slipstra_ipc::SyncState::Syncing => "Syncing".into(),
            slipstra_ipc::SyncState::Paused => "Paused".into(),
            slipstra_ipc::SyncState::SignedOut => "Not signed in".into(),
        },
        _ => "Slipstra isn't running".into(),
    }
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // The updater installs `ring` for TLS unless a provider is set already. aws-lc-rs offers
    // the hybrid post-quantum key exchange X25519MLKEM768 first.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            wait_for_change,
            window::window_material,
            add_folder,
            scan,
            agent_alive,
            agent_status,
            timeline,
            undo,
            account,
            sign_in_start,
            sign_in_finish,
            devices,
            approve_device,
            revoke_device,
            recover,
            sign_out,
            share_candidates,
            set_synced,
            synced_items,
            skip_items,
            clipboard,
            clipboard_sync,
            clipboard_copy,
            clipboard_image,
            clipboard_delete,
            conflicts,
            resolve_conflict,
            move_overview,
            app_icons,
            app_updates,
            update_app,
            move_start,
            move_brief,
            brief_act,
            brief_mark,
            confirm_match,
            update_status,
            check_for_update,
            restart_to_update
        ])
        .setup(|app| {
            app.manage(update::Updates::new(update::enabled(app.handle())));
            let status = MenuItem::with_id(app, "status", "Checking agent…", false, None::<&str>)?;
            let open = MenuItem::with_id(app, "open", "Open Slipstra", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let restart = MenuItem::with_id(
                app,
                "restart-to-update",
                "Slipstra is up to date",
                false,
                None::<&str>,
            )?;
            let menu = Menu::with_items(app, &[&status, &restart, &open, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("Slipstra")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main(app),
                    "restart-to-update" => {
                        let _ = update::install_and_restart(app);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            // Offer the restart in the tray once an update is downloaded.
            {
                use tauri::Listener;
                app.listen("update-status", move |event| {
                    let ready = serde_json::from_str::<serde_json::Value>(event.payload())
                        .ok()
                        .filter(|v| v["state"] == "ready")
                        .and_then(|v| v["version"].as_str().map(String::from));
                    match ready {
                        Some(v) => {
                            let _ = restart.set_text(format!("Restart to update to {v}"));
                            let _ = restart.set_enabled(true);
                        }
                        None => {
                            let _ = restart.set_text("Slipstra is up to date");
                            let _ = restart.set_enabled(false);
                        }
                    }
                });
            }

            // Run the agent this app shipped with, then keep the app itself up to date.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let version = handle.package_info().version.to_string();
                if let Err(e) = update::ensure_agent(&version).await {
                    eprintln!("slipstra: couldn't start the agent: {e}");
                }
                update::spawn(handle, api_url());
            });

            // Keep the tray's status line current.
            tauri::async_runtime::spawn(async move {
                loop {
                    let _ = status.set_text(status_text().await);
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window hides it; the app keeps running in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Slipstra");
}
