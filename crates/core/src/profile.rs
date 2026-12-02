use serde::{Deserialize, Serialize};

use crate::hlc::Hlc;

pub const SCHEMA_VERSION: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Macos,
    Linux,
}

impl Os {
    /// The operating system this binary was built for.
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    App,
    Extension,
    Look,
    Setting,
    Shortcut,
    AppConfig,
    Dev,
    Snippet,
    File,
    Font,
    Wifi,
    GameSave,
    Clipboard,
    /// Two computers changed the same item at once; see [`crate::conflict`].
    Conflict,
}

/// Override layer. A value on a narrower layer wins on the machines it covers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "layer", rename_all = "lowercase", deny_unknown_fields)]
pub enum Scope {
    Everywhere,
    Os {
        os: Os,
    },
    Device {
        #[serde(rename = "deviceId")]
        device_id: String,
    },
}

impl Scope {
    /// Higher is narrower: device beats OS beats everywhere.
    pub fn specificity(&self) -> u8 {
        match self {
            Scope::Everywhere => 0,
            Scope::Os { .. } => 1,
            Scope::Device { .. } => 2,
        }
    }
}

/// An entry inside an app's own collection, e.g. a Steam game or a Chrome profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubItem {
    pub id: String,
    pub label: String,
    pub selected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Item {
    /// Stable key, `<category>:<name>`.
    pub id: String,
    pub category: Category,
    pub scope: Scope,
    pub version: Hlc,
    /// The version this edit replaced, as the computer that made it knew it. Set by sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Hlc>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<SubItem>>,
    pub value: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub schema_version: u32,
    pub profile_id: String,
    pub items: Vec<Item>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../packages/schema/fixtures/profile.example.json");

    #[test]
    fn parses_shared_fixture() {
        let p: Profile = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(p.schema_version, SCHEMA_VERSION);
        assert_eq!(p.items.len(), 4);
        let steam = p.items.iter().find(|i| i.id == "app:steam").unwrap();
        assert_eq!(steam.children.as_ref().unwrap().len(), 2);
        assert_eq!(
            p.items[3].scope,
            Scope::Device {
                device_id: "gaming-pc".into()
            }
        );
    }

    #[test]
    fn round_trips_fixture() {
        let p: Profile = serde_json::from_str(FIXTURE).unwrap();
        let again: Profile = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(p, again);
    }
}
