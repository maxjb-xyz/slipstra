//! The macOS wallpaper store (macOS 14 and later):
//! `~/Library/Application Support/com.apple.wallpaper/Store/Index.plist`.
//!
//! It holds the desktop picture and the screen saver as "choices", each with a provider
//! (`com.apple.wallpaper.choice.image`, `.aerials`, `.dynamic`, ...), files and an opaque
//! configuration. They live under `AllSpacesAndDisplays`, or under `Displays` / `Spaces`
//! when set per display or per desktop, with `SystemDefault` as the fallback. Moving
//! (aerial) wallpapers have no file at all: the configuration names an asset that
//! `idleassetsd` downloads.
//!
//! Parsing and editing are plain functions over the plist, so they're tested anywhere.

use base64::Engine as _;
use plist::{Dictionary, Value};
use serde::{Deserialize, Serialize};

pub const IMAGE: &str = "com.apple.wallpaper.choice.image";
pub const AERIALS: &str = "com.apple.wallpaper.choice.aerials";

/// One choice from the store, carried whole so another Mac shows exactly the same thing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MacChoice {
    pub provider: String,
    /// The choice dictionary as a binary plist, base64.
    pub choice: String,
    /// Paths of the files the choice uses (pictures, a Dynamic Desktop `.heic`).
    pub files: Vec<String>,
    /// The aerial asset a moving wallpaper or screen saver plays.
    pub asset_id: Option<String>,
}

impl MacChoice {
    /// A moving wallpaper or screen saver (an aerial).
    pub fn moving(&self) -> bool {
        self.provider == AERIALS
    }
}

/// The desktop and screen saver choices in effect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Store {
    pub desktop: Option<MacChoice>,
    pub idle: Option<MacChoice>,
}

/// Read the choices in effect from `Index.plist` bytes (binary or XML).
pub fn parse_store(bytes: &[u8]) -> Option<Store> {
    let root = Value::from_reader(std::io::Cursor::new(bytes)).ok()?;
    let root = root.as_dictionary()?;
    // Where the person set it: everywhere, per display, per desktop; then the default.
    let mut places: Vec<&Dictionary> = Vec::new();
    if let Some(d) = root
        .get("AllSpacesAndDisplays")
        .and_then(Value::as_dictionary)
    {
        places.push(d);
    }
    for top in ["Displays", "Spaces"] {
        if let Some(d) = root.get(top).and_then(Value::as_dictionary) {
            collect_places(d, &mut places);
        }
    }
    if let Some(d) = root.get("SystemDefault").and_then(Value::as_dictionary) {
        places.push(d);
    }
    let first = |part: &str| places.iter().find_map(|p| choice_in(p, part));
    Some(Store {
        desktop: first("Desktop"),
        idle: first("Idle"),
    })
}

/// Every dictionary under `d` that holds a `Desktop` or `Idle` part, depth first.
fn collect_places<'a>(d: &'a Dictionary, out: &mut Vec<&'a Dictionary>) {
    if d.contains_key("Desktop") || d.contains_key("Idle") {
        out.push(d);
    }
    for v in d.values() {
        if let Some(child) = v.as_dictionary() {
            collect_places(child, out);
        }
    }
}

/// The first choice of `part` (`Desktop` or `Idle`) in one place.
fn choice_in(place: &Dictionary, part: &str) -> Option<MacChoice> {
    let choice = place
        .get(part)?
        .as_dictionary()?
        .get("Content")?
        .as_dictionary()?
        .get("Choices")?
        .as_array()?
        .first()?
        .as_dictionary()?;
    let provider = choice.get("Provider")?.as_string()?.to_string();
    let files = choice
        .get("Files")
        .and_then(Value::as_array)
        .map(|fs| {
            fs.iter()
                .filter_map(|f| f.as_dictionary()?.get("relative")?.as_string())
                .filter_map(crate::look::parse_file_url)
                .collect()
        })
        .unwrap_or_default();
    let asset_id = choice
        .get("Configuration")
        .and_then(Value::as_data)
        .and_then(asset_id);
    let mut bin = Vec::new();
    Value::Dictionary(choice.clone())
        .to_writer_binary(&mut bin)
        .ok()?;
    Some(MacChoice {
        provider,
        choice: base64::engine::general_purpose::STANDARD.encode(bin),
        files,
        asset_id,
    })
}

/// The aerial asset a choice's configuration names: an `assetID` anywhere in it.
pub fn asset_id(config: &[u8]) -> Option<String> {
    let v = Value::from_reader(std::io::Cursor::new(config)).ok()?;
    find_asset(&v)
}

fn find_asset(v: &Value) -> Option<String> {
    match v {
        Value::Dictionary(d) => d
            .iter()
            .find_map(|(k, v)| {
                (k.eq_ignore_ascii_case("assetID"))
                    .then(|| v.as_string().map(str::to_string))
                    .flatten()
            })
            .or_else(|| d.values().find_map(find_asset)),
        Value::Array(a) => a.iter().find_map(find_asset),
        _ => None,
    }
}

/// Put `choice` in effect for `part` (`Desktop` or `Idle`) on every display and desktop:
/// in `AllSpacesAndDisplays` and in each per-display or per-desktop place that sets it.
/// Other parts and keys are kept. Returns the new store as a binary plist.
pub fn set_choice(store: Option<&[u8]>, part: &str, choice: &MacChoice) -> Result<Vec<u8>, String> {
    let bin = base64::engine::general_purpose::STANDARD
        .decode(&choice.choice)
        .map_err(|e| format!("bad wallpaper choice: {e}"))?;
    let new_choice = Value::from_reader(std::io::Cursor::new(bin))
        .map_err(|e| format!("bad wallpaper choice: {e}"))?;
    let mut root = match store {
        Some(b) => Value::from_reader(std::io::Cursor::new(b))
            .map_err(|e| format!("can't read the wallpaper store: {e}"))?,
        None => Value::Dictionary(Dictionary::new()),
    };
    let root_d = root
        .as_dictionary_mut()
        .ok_or("the wallpaper store isn't a dictionary")?;
    put(
        dict_at(root_d, "AllSpacesAndDisplays"),
        part,
        &new_choice,
        true,
    );
    for top in ["Displays", "Spaces"] {
        if let Some(d) = root_d.get_mut(top).and_then(Value::as_dictionary_mut) {
            put_everywhere(d, part, &new_choice);
        }
    }
    let mut out = Vec::new();
    root.to_writer_binary(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn put_everywhere(d: &mut Dictionary, part: &str, choice: &Value) {
    if d.contains_key(part) {
        put(d, part, choice, false);
    }
    for v in d.values_mut() {
        if let Some(child) = v.as_dictionary_mut() {
            put_everywhere(child, part, choice);
        }
    }
}

/// Set `place.part.Content.Choices = [choice]`, creating the part when `create`.
fn put(place: &mut Dictionary, part: &str, choice: &Value, create: bool) {
    if !create && !place.contains_key(part) {
        return;
    }
    let part = dict_at(place, part);
    let content = dict_at(part, "Content");
    content.insert("Choices".into(), Value::Array(vec![choice.clone()]));
    for key in ["Shuffle", "EncodedOptionValues"] {
        if !content.contains_key(key) {
            content.insert(key.into(), Value::String("$null".into()));
        }
    }
    let now = plist::Date::from(std::time::SystemTime::now());
    part.insert("LastSet".into(), Value::Date(now));
    part.insert("LastUse".into(), Value::Date(now));
}

/// The dictionary under `key`, made (or replacing a non-dictionary) when it isn't one.
fn dict_at<'a>(d: &'a mut Dictionary, key: &str) -> &'a mut Dictionary {
    if !d.get(key).is_some_and(|v| v.as_dictionary().is_some()) {
        d.insert(key.into(), Value::Dictionary(Dictionary::new()));
    }
    d.get_mut(key)
        .and_then(Value::as_dictionary_mut)
        .expect("just made a dictionary")
}

/// The name of an aerial from `idleassetsd`'s `entries.json`, by asset id.
pub fn aerial_name(entries_json: &str, id: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(entries_json).ok()?;
    v.get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("id").and_then(|i| i.as_str()) == Some(id))
        .and_then(|a| a.get("accessibilityLabel").and_then(|l| l.as_str()))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(provider: &str, file: Option<&str>, asset: Option<&str>) -> Value {
        let mut c = Dictionary::new();
        c.insert("Provider".into(), Value::String(provider.into()));
        let files = file
            .map(|f| {
                let mut d = Dictionary::new();
                d.insert("relative".into(), Value::String(format!("file://{f}")));
                vec![Value::Dictionary(d)]
            })
            .unwrap_or_default();
        c.insert("Files".into(), Value::Array(files));
        let mut cfg = Dictionary::new();
        if let Some(a) = asset {
            cfg.insert("assetID".into(), Value::String(a.into()));
        }
        let mut cfg_bin = Vec::new();
        Value::Dictionary(cfg)
            .to_writer_binary(&mut cfg_bin)
            .unwrap();
        c.insert("Configuration".into(), Value::Data(cfg_bin));
        Value::Dictionary(c)
    }

    fn part(choice: Value) -> Value {
        let mut content = Dictionary::new();
        content.insert("Choices".into(), Value::Array(vec![choice]));
        let mut p = Dictionary::new();
        p.insert("Content".into(), Value::Dictionary(content));
        Value::Dictionary(p)
    }

    fn place(desktop: Option<Value>, idle: Option<Value>) -> Value {
        let mut d = Dictionary::new();
        if let Some(x) = desktop {
            d.insert("Desktop".into(), part(x));
        }
        if let Some(x) = idle {
            d.insert("Idle".into(), part(x));
        }
        Value::Dictionary(d)
    }

    fn store(entries: Vec<(&str, Value)>) -> Vec<u8> {
        let mut root = Dictionary::new();
        for (k, v) in entries {
            root.insert(k.into(), v);
        }
        let mut out = Vec::new();
        Value::Dictionary(root).to_writer_binary(&mut out).unwrap();
        out
    }

    #[test]
    fn reads_a_moving_wallpaper_and_screen_saver() {
        let bytes = store(vec![(
            "AllSpacesAndDisplays",
            place(
                Some(choice(AERIALS, None, Some("ABC-123"))),
                Some(choice(AERIALS, None, Some("ABC-123"))),
            ),
        )]);
        let s = parse_store(&bytes).unwrap();
        let d = s.desktop.unwrap();
        assert!(d.moving());
        assert_eq!(d.asset_id.as_deref(), Some("ABC-123"));
        assert!(d.files.is_empty());
        assert!(s.idle.unwrap().moving());
    }

    #[test]
    fn finds_a_wallpaper_set_for_one_display() {
        let mut displays = Dictionary::new();
        displays.insert(
            "37D8832A-2D66-02CA-B9F7-8F30A301B230".into(),
            place(
                Some(choice(
                    IMAGE,
                    Some("/Users/m/Pictures/Lake%20View.jpg"),
                    None,
                )),
                None,
            ),
        );
        let bytes = store(vec![
            ("Displays", Value::Dictionary(displays)),
            (
                "SystemDefault",
                place(
                    Some(choice("com.apple.wallpaper.choice.dynamic", None, None)),
                    None,
                ),
            ),
        ]);
        let d = parse_store(&bytes).unwrap().desktop.unwrap();
        assert_eq!(d.provider, IMAGE);
        assert_eq!(d.files, vec!["/Users/m/Pictures/Lake View.jpg".to_string()]);
    }

    #[test]
    fn setting_a_choice_covers_every_display_and_keeps_the_rest() {
        let mut displays = Dictionary::new();
        displays.insert(
            "screen-1".into(),
            place(Some(choice(IMAGE, Some("/old.jpg"), None)), None),
        );
        let before = store(vec![
            (
                "AllSpacesAndDisplays",
                place(None, Some(choice(AERIALS, None, Some("SAVER")))),
            ),
            ("Displays", Value::Dictionary(displays)),
        ]);
        let wanted = parse_store(&store(vec![(
            "AllSpacesAndDisplays",
            place(Some(choice(AERIALS, None, Some("NEW"))), None),
        )]))
        .unwrap()
        .desktop
        .unwrap();
        let after = set_choice(Some(&before), "Desktop", &wanted).unwrap();
        let s = parse_store(&after).unwrap();
        assert_eq!(s.desktop.unwrap().asset_id.as_deref(), Some("NEW"));
        // The screen saver is untouched.
        assert_eq!(s.idle.unwrap().asset_id.as_deref(), Some("SAVER"));
        // The per-display picture was replaced too, so no display keeps the old one.
        let root = Value::from_reader(std::io::Cursor::new(&after)).unwrap();
        let screen = root.as_dictionary().unwrap()["Displays"]
            .as_dictionary()
            .unwrap()["screen-1"]
            .as_dictionary()
            .unwrap()
            .clone();
        assert_eq!(
            choice_in(&screen, "Desktop").unwrap().asset_id.as_deref(),
            Some("NEW")
        );
    }

    #[test]
    fn aerial_names_come_from_the_asset_list() {
        let json = r#"{"assets":[{"id":"ABC","accessibilityLabel":"Sonoma Horizon"}]}"#;
        assert_eq!(aerial_name(json, "ABC").as_deref(), Some("Sonoma Horizon"));
        assert_eq!(aerial_name(json, "XYZ"), None);
    }
}
