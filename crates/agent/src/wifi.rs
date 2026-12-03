//! Wi-Fi passwords, read when the person turns a network on in My Setup.
//!
//! The scan lists networks by name only. When one is picked, this reads its password from
//! the OS (a Mac shows its keychain prompt) and puts it in the item, which then travels
//! end-to-end encrypted like everything else. Nothing is read for networks that aren't
//! picked.

use serde_json::Value;
use slipstra_core::{Category, Item};
use slipstra_scan::wifi::{read_secret, PREFIX};

/// Fill in the password of each Wi-Fi network being turned on.
pub async fn fill(os: slipstra_core::Os, items: Vec<Item>) -> Result<Vec<Item>, String> {
    let needs = |i: &Item| {
        i.category == Category::Wifi
            && i.id.starts_with(PREFIX)
            && !i.deleted
            && !i.value.contains_key("ssid")
    };
    if !items.iter().any(needs) {
        return Ok(items);
    }
    tokio::task::spawn_blocking(move || {
        items
            .into_iter()
            .map(|mut i| {
                if needs(&i) {
                    let name = i
                        .value
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| i.id.trim_start_matches(PREFIX).to_string());
                    let s = read_secret(os, &name, slipstra_scan::settings::run_here)?;
                    i.value.insert("ssid".into(), s.ssid.into());
                    i.value.insert("security".into(), s.security.into());
                    if let Some(pw) = s.password {
                        i.value.insert("password".into(), pw.into());
                    }
                }
                Ok(i)
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?
}
