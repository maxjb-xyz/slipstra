//! Clipboard history: watching the clipboard on each OS, and the rules for the synced history.
//!
//! Each copy is a synced item `clip:<millis>-<random>` (category `clipboard`, everywhere) with
//! `{ "text", "from", "fromName", "at" }`. Only text is kept, up to [`MAX_BYTES`]. The history keeps the
//! newest [`MAX_ENTRIES`] copies from the last [`MAX_AGE_MILLIS`]; older ones are deleted.
//!
//! Copies that a password manager marks as concealed are never recorded:
//!
//! - macOS: `org.nspasteboard.ConcealedType` (and `TransientType`) on the pasteboard;
//! - Windows: the `ExcludeClipboardContentFromMonitorProcessing` format, or
//!   `CanIncludeInClipboardHistory` set to 0.
//!
//! Linux has no portable hint that the watcher can read yet, which the app says.
//!
//! Sync is off until the person turns it on: the synced item `setting:clipboard-sync`
//! with `{ "enabled": true }`.

mod platform;

use serde_json::{json, Map, Value};
use slipstra_core::{Category, Hlc, Item, Scope};

pub use platform::system;

pub const SETTING_ID: &str = "setting:clipboard-sync";
pub const PREFIX: &str = "clip:";
pub const MAX_ENTRIES: usize = 100;
pub const MAX_AGE_MILLIS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_BYTES: usize = 64 * 1024;
/// A copy from another computer goes on this clipboard only if it's this fresh.
pub const DELIVER_WITHIN_MILLIS: u64 = 2 * 60 * 1000;

#[derive(Debug, thiserror::Error)]
pub enum ClipboardError {
    #[error("clipboard isn't available: {0}")]
    Unavailable(String),
}

pub type Result<T> = std::result::Result<T, ClipboardError>;

/// What was just copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub text: String,
    /// A password manager asked for this copy to be left out of history.
    pub concealed: bool,
}

/// The system clipboard, behind a trait so the agent can be tested with a fake.
pub trait Clipboard: Send {
    /// What was copied since the last call, if anything. Only text is reported.
    fn changed(&mut self) -> Result<Option<Copied>>;
    /// Put text on the clipboard. It isn't reported back by `changed`.
    fn set(&mut self, text: &str) -> Result<()>;
}

/// Whether `item` is a clipboard history entry.
pub fn is_clip(item: &Item) -> bool {
    item.category == Category::Clipboard && item.id.starts_with(PREFIX)
}

/// Whether the synced profile has clipboard sync switched on.
pub fn enabled(items: &[Item]) -> bool {
    items
        .iter()
        .filter(|i| i.id == SETTING_ID && !i.deleted && i.scope == Scope::Everywhere)
        .max_by(|a, b| a.version.cmp(&b.version))
        .and_then(|i| i.value.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn item(id: String, category: Category, value: Value) -> Item {
    let Value::Object(value) = value else {
        unreachable!("values are built as objects")
    };
    Item {
        id,
        category,
        scope: Scope::Everywhere,
        version: Hlc {
            millis: 0,
            counter: 0,
            node: "local".into(),
        },
        deleted: false,
        excluded_on: vec![],
        children: None,
        value,
    }
}

/// The setting item that switches clipboard sync on or off on every computer.
pub fn setting(enabled: bool) -> Item {
    item(
        SETTING_ID.into(),
        Category::Setting,
        json!({ "enabled": enabled }),
    )
}

/// Whether a copy should be recorded at all.
pub fn keep(copied: &Copied) -> bool {
    !copied.concealed && !copied.text.trim().is_empty() && copied.text.len() <= MAX_BYTES
}

/// A new history entry for `text`, copied on device `from` (shown as `from_name`) at
/// `now_millis`.
pub fn entry(text: &str, from: &str, from_name: &str, now_millis: u64) -> Item {
    let rand = uuid::Uuid::new_v4().simple().to_string();
    item(
        format!("{PREFIX}{now_millis:013}-{}", &rand[..8]),
        Category::Clipboard,
        json!({ "text": text, "from": from, "fromName": from_name, "at": now_millis }),
    )
}

/// When an entry was copied.
pub fn copied_at(item: &Item) -> u64 {
    item.value.get("at").and_then(Value::as_u64).unwrap_or(0)
}

/// The entry's text.
pub fn text(item: &Item) -> &str {
    item.value.get("text").and_then(Value::as_str).unwrap_or("")
}

/// Live history entries, newest first.
pub fn history(items: &[Item]) -> Vec<&Item> {
    let mut out: Vec<&Item> = items.iter().filter(|i| is_clip(i) && !i.deleted).collect();
    out.sort_by(|a, b| copied_at(b).cmp(&copied_at(a)).then(b.id.cmp(&a.id)));
    out
}

/// Tombstones for entries past the limits: older than [`MAX_AGE_MILLIS`] or beyond the
/// newest [`MAX_ENTRIES`].
pub fn prune(items: &[Item], now_millis: u64) -> Vec<Item> {
    history(items)
        .into_iter()
        .enumerate()
        .filter(|(n, i)| {
            *n >= MAX_ENTRIES || now_millis.saturating_sub(copied_at(i)) > MAX_AGE_MILLIS
        })
        .map(|(_, i)| Item {
            deleted: true,
            value: Map::new(),
            ..i.clone()
        })
        .collect()
}

/// The newest entry from another computer that should go on this clipboard: copied within
/// [`DELIVER_WITHIN_MILLIS`] and newer than anything copied here.
pub fn to_deliver<'a>(
    items: &'a [Item],
    this_device: &str,
    last_local_copy: u64,
    now_millis: u64,
) -> Option<&'a Item> {
    let newest = *history(items).first()?;
    let from = newest
        .value
        .get("from")
        .and_then(Value::as_str)
        .unwrap_or("");
    let at = copied_at(newest);
    (from != this_device
        && at > last_local_copy
        && now_millis.saturating_sub(at) <= DELIVER_WITHIN_MILLIS)
        .then_some(newest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60 * 1000;
    const NOW: u64 = 1_796_000_000_000;

    #[test]
    fn records_only_plain_text_copies() {
        let c = |text: &str, concealed| Copied {
            text: text.into(),
            concealed,
        };
        assert!(keep(&c("hello", false)));
        assert!(!keep(&c("hunter2", true)));
        assert!(!keep(&c("   \n", false)));
        assert!(!keep(&c(&"x".repeat(MAX_BYTES + 1), false)));
    }

    #[test]
    fn setting_is_off_until_turned_on() {
        assert!(!enabled(&[]));
        let mut on = setting(true);
        on.version = "1796000000000-0000-a".parse().unwrap();
        assert!(enabled(&[on.clone()]));
        let mut off = setting(false);
        off.version = "1796000000001-0000-b".parse().unwrap();
        assert!(!enabled(&[on, off]));
    }

    #[test]
    fn prunes_old_and_extra_entries() {
        let mut items: Vec<Item> = (0..MAX_ENTRIES as u64 + 5)
            .map(|n| entry(&format!("copy {n}"), "laptop", "Laptop", NOW - n * 1000))
            .collect();
        items.push(entry("old", "laptop", "Laptop", NOW - 8 * DAY));
        let gone = prune(&items, NOW);
        assert_eq!(gone.len(), 6);
        assert!(gone.iter().all(|i| i.deleted && i.value.is_empty()));
        let kept = history(&items);
        assert_eq!(text(kept[0]), "copy 0");
    }

    #[test]
    fn delivers_only_fresh_copies_from_elsewhere() {
        let mine = entry("mine", "laptop", "Laptop", NOW - 5000);
        let theirs = entry("theirs", "desktop", "Desktop", NOW - 1000);
        let items = vec![mine.clone(), theirs.clone()];
        assert_eq!(
            to_deliver(&items, "laptop", NOW - 5000, NOW).map(|i| &i.id),
            Some(&theirs.id)
        );
        // Copied here after it arrived: leave the clipboard alone.
        assert!(to_deliver(&items, "laptop", NOW - 500, NOW).is_none());
        // Too old.
        assert!(to_deliver(&items, "laptop", 0, NOW + DELIVER_WITHIN_MILLIS + 1).is_none());
        // Our own copy.
        assert!(to_deliver(&items, "desktop", 0, NOW).is_none());
    }
}
