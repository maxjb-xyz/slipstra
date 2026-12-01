//! Desktop shell. The UI asks the background agent for data over the local API and falls back
//! to scanning in-process when the agent isn't running yet. Closing the window keeps the app in
//! the tray/menu bar, which shows the agent's status.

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
            slipstra_ipc::SyncState::SignedOut => "Agent running, not signed in".into(),
        },
        _ => "Agent not running".into(),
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
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![scan, agent_status])
        .setup(|app| {
            let status = MenuItem::with_id(app, "status", "Checking agent…", false, None::<&str>)?;
            let open = MenuItem::with_id(app, "open", "Open Slipstra", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&status, &open, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .tooltip("Slipstra")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main(app),
                    "quit" => app.exit(0),
                    _ => {}
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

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
