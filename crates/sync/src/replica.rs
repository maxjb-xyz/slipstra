//! The local copy of the profile: every item on every scope layer, the clock, how far this
//! device has read the hub's log, and which local edits still need pushing.
//!
//! Stored as `sync/replica.json` in the agent's data folder, written atomically.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use slipstra_core::layers::merge;
use slipstra_core::{Hlc, HlcClock, Item, Scope};

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// An item's identity on the hub: its id on one scope layer.
pub type ItemRef = (String, Scope);

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    items: Vec<Item>,
    /// The last hub sequence number this device has read.
    cursor: u64,
    clock: Option<Hlc>,
    /// Local edits not yet acknowledged by the hub.
    pending: Vec<ItemRef>,
}

pub struct Replica {
    path: PathBuf,
    stored: Stored,
    clock: HlcClock,
}

impl Replica {
    pub fn open(dir: &Path, device_id: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("replica.json");
        let stored: Stored = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(std::io::Error::other)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::default(),
            Err(e) => return Err(e),
        };
        let clock = HlcClock::resume(device_id, stored.clock.clone());
        Ok(Self {
            path,
            stored,
            clock,
        })
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        self.stored.clock = self.clock.last().cloned();
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.stored)?)?;
        std::fs::rename(tmp, &self.path)
    }

    pub fn items(&self) -> &[Item] {
        &self.stored.items
    }

    pub fn cursor(&self) -> u64 {
        self.stored.cursor
    }

    pub fn set_cursor(&mut self, seq: u64) {
        self.stored.cursor = self.stored.cursor.max(seq);
    }

    /// Edits made on this device: stamp each with a new clock value, keep it, mark it for push.
    /// Returns the stamped items.
    pub fn edit(&mut self, edits: Vec<Item>) -> Vec<Item> {
        let mut stamped = Vec::with_capacity(edits.len());
        for mut item in edits {
            item.version = self.clock.tick(now_millis());
            let r = (item.id.clone(), item.scope.clone());
            if !self.stored.pending.contains(&r) {
                self.stored.pending.push(r);
            }
            stamped.push(item.clone());
            merge(&mut self.stored.items, [item]);
        }
        stamped
    }

    /// Items from other devices. Newer versions win per (id, scope); returns whether anything
    /// changed here.
    pub fn receive(&mut self, items: Vec<Item>) -> bool {
        let mut changed = false;
        for item in items {
            self.clock.observe(&item.version, now_millis());
            let newer = self
                .stored
                .items
                .iter()
                .find(|i| i.id == item.id && i.scope == item.scope)
                .map_or(true, |i| item.version > i.version);
            if newer {
                changed = true;
                merge(&mut self.stored.items, [item]);
            }
        }
        changed
    }

    /// Current versions of the items waiting to be pushed.
    pub fn pending(&self) -> Vec<Item> {
        let refs = &self.stored.pending;
        self.stored
            .items
            .iter()
            .filter(|i| {
                refs.iter()
                    .any(|(id, scope)| *id == i.id && *scope == i.scope)
            })
            .cloned()
            .collect()
    }

    /// The hub acknowledged these exact versions; later edits to the same items stay pending.
    pub fn pushed(&mut self, sent: &[Item]) {
        let items = &self.stored.items;
        self.stored.pending.retain(|(id, scope)| {
            let current = items.iter().find(|i| &i.id == id && &i.scope == scope);
            let acked = sent.iter().find(|s| &s.id == id && &s.scope == scope);
            match (current, acked) {
                (Some(c), Some(a)) => c.version > a.version,
                (_, None) => true,
                (None, Some(_)) => false,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use slipstra_core::{Category, Os};

    use super::*;

    fn item(id: &str, scope: Scope, v: i64) -> Item {
        Item {
            id: id.into(),
            category: Category::Look,
            scope,
            version: "0000000000000-0000-x".parse().unwrap(),
            deleted: false,
            excluded_on: vec![],
            children: None,
            value: json!({ "v": v }).as_object().unwrap().clone(),
        }
    }

    #[test]
    fn edits_are_stamped_kept_and_pending_until_acked() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let sent = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        assert_eq!(sent[0].version.node, "dev_a");
        assert_eq!(r.pending().len(), 1);
        // A second edit before the ack keeps it pending after the first ack.
        let second = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 2)]);
        assert!(second[0].version > sent[0].version);
        r.pushed(&sent);
        assert_eq!(r.pending().len(), 1);
        r.pushed(&second);
        assert!(r.pending().is_empty());
        assert_eq!(r.items().len(), 1);
    }

    #[test]
    fn receive_keeps_the_newest_per_scope() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let mine = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        let mut older = item("look:dark-mode", Scope::Everywhere, 0);
        older.version = "0000000000001-0000-dev_b".parse().unwrap();
        assert!(!r.receive(vec![older]));
        let mut newer = item("look:dark-mode", Scope::Everywhere, 9);
        newer.version = Hlc {
            millis: mine[0].version.millis + 1000,
            counter: 0,
            node: "dev_b".into(),
        };
        let mac_only = item("look:dark-mode", Scope::Os { os: Os::Macos }, 5);
        assert!(r.receive(vec![newer.clone(), mac_only]));
        assert_eq!(r.items().len(), 2);
        assert!(r.items().contains(&newer));
        // Local stamps now sort after what was seen.
        let next = r.edit(vec![item("app:x", Scope::Everywhere, 1)]);
        assert!(next[0].version > newer.version);
    }

    #[test]
    fn state_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let first = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        r.set_cursor(42);
        r.set_cursor(7);
        r.save().unwrap();
        let mut again = Replica::open(dir.path(), "dev_a").unwrap();
        assert_eq!(again.cursor(), 42);
        assert_eq!(again.pending().len(), 1);
        let next = again.edit(vec![item("app:x", Scope::Everywhere, 1)]);
        assert!(next[0].version > first[0].version);
    }
}
