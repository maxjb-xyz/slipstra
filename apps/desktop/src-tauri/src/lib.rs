//! Desktop shell. In Phase 1 the UI talks to the background agent over the local API; for now
//! the scan command runs in-process so the first-run screen works without the agent installed.

#[tauri::command]
async fn scan() -> Result<slipstra_scan::ScanReport, String> {
    tauri::async_runtime::spawn_blocking(slipstra_scan::scan)
        .await
        .map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![scan])
        .run(tauri::generate_context!())
        .expect("error while running Slipstra");
}
