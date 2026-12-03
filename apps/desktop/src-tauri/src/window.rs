//! The window's frame, made to belong to each operating system rather than sit in a generic box.
//!
//! - macOS: no title bar; the traffic lights sit in the sidebar, which shows the system's
//!   translucent sidebar material (tauri.conf.json, `tauri.macos.conf.json`).
//! - Windows: no system title bar; the page draws Windows 11 caption buttons and the window
//!   shows Mica behind the sidebar (`tauri.windows.conf.json`). Windows 10 has no Mica, so the
//!   page keeps its own solid background there.
//! - Linux: no system title bar; the page draws GNOME/KDE-style round window buttons
//!   (`tauri.linux.conf.json`).

/// Puts the system material behind the window, where this OS has one. The page keeps its own
/// opaque background unless this says the material is showing.
#[tauri::command]
pub fn window_material(window: tauri::WebviewWindow) -> bool {
    apply(&window)
}

#[cfg(target_os = "macos")]
fn apply(window: &tauri::WebviewWindow) -> bool {
    use tauri::window::{Effect, EffectState, EffectsBuilder};
    window
        .set_effects(
            EffectsBuilder::new()
                .effect(Effect::Sidebar)
                .state(EffectState::FollowsWindowActiveState)
                .build(),
        )
        .is_ok()
}

#[cfg(windows)]
fn apply(window: &tauri::WebviewWindow) -> bool {
    use tauri::window::{Effect, EffectsBuilder};
    if !has_mica() {
        return false;
    }
    window
        .set_effects(EffectsBuilder::new().effect(Effect::Mica).build())
        .is_ok()
}

#[cfg(not(any(target_os = "macos", windows)))]
fn apply(_window: &tauri::WebviewWindow) -> bool {
    false
}

/// Mica arrived in Windows 11 (build 22000).
#[cfg(windows)]
fn has_mica() -> bool {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|b| b.trim().parse::<u32>().ok())
        .is_some_and(|b| b >= 22000)
}
