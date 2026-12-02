//! The local copy of the profile: every item on every scope layer, the clock, how far this
//! device has read the hub's log, and which local edits still need pushing.
//!
//! Stored as `sync/replica.json` in the agent's data folder, written atomically.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use slipstra_core::conflict;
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
    device_id: String,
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
            device_id: device_id.to_string(),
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

    pub fn find(&self, id: &str, scope: &Scope) -> Option<&Item> {
        self.stored
            .items
            .iter()
            .find(|i| i.id == id && i.scope == *scope)
    }

    /// Edits made on this device: stamp each with a new clock value and the version it
    /// replaces, keep it, mark it for push. Returns the stamped items.
    pub fn edit(&mut self, edits: Vec<Item>) -> Vec<Item> {
        let mut stamped = Vec::with_capacity(edits.len());
        for mut item in edits {
            item.base = self.find(&item.id, &item.scope).map(|i| i.version.clone());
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
    ///
    /// When the two versions were made without seeing each other, the losing one is kept in
    /// a conflict record (see [`conflict`]) and pushed, so every computer can show it.
    pub fn receive(&mut self, items: Vec<Item>) -> bool {
        let mut changed = false;
        let mut found = Vec::new();
        for item in items {
            self.clock.observe(&item.version, now_millis());
            let current = self.find(&item.id, &item.scope).cloned();
            match current {
                Some(c) if item.version <= c.version => {
                    if item.version < c.version && conflict::clashes(&c, &item) {
                        found.push((item, c.version));
                    }
                }
                current => {
                    if let Some(c) = current.filter(|c| conflict::clashes(&item, c)) {
                        found.push((c, item.version.clone()));
                    }
                    changed = true;
                    merge(&mut self.stored.items, [item]);
                }
            }
        }
        let records: Vec<Item> = found
            .into_iter()
            .map(|(lost, won)| conflict::record(&lost, &won, &self.device_id, now_millis()))
            .filter(|r| {
                // Already noticed (or settled) by this or another computer.
                self.find(&r.id, &r.scope).is_none()
            })
            .collect();
        if !records.is_empty() {
            self.edit(records);
        }
        changed
    }

    /// The person decided what these items should be: settle their open conflicts
    /// everywhere. Returns how many were settled.
    pub fn settle(&mut self, refs: &[ItemRef]) -> usize {
        let done: Vec<Item> = conflict::open(&self.stored.items)
            .into_iter()
            .filter(|(_, c)| refs.iter().any(|(id, s)| *id == c.item_id && *s == c.scope))
            .map(|(record, _)| conflict::settled(record))
            .collect();
        let n = done.len();
        if n > 0 {
            self.edit(done);
        }
        n
    }

    /// Settle a conflict, either keeping what won or putting the losing version back.
    /// Returns the items the choice changed.
    pub fn resolve(&mut self, record_id: &str, use_lost: bool) -> Result<Vec<Item>, String> {
        let (record, c) = conflict::open(&self.stored.items)
            .into_iter()
            .find(|(r, _)| r.id == record_id)
            .map(|(r, c)| (r.clone(), c))
            .ok_or_else(|| format!("{record_id} isn't an open conflict"))?;
        let mut edits = vec![conflict::settled(&record)];
        if use_lost {
            edits.push(conflict::restore(&c.lost, self.find(&c.item_id, &c.scope)));
        }
        let stamped = self.edit(edits);
        // Other open conflicts on the same item are settled by this choice too.
        self.settle(&[(c.item_id, c.scope)]);
        Ok(stamped)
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
            base: None,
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
        newer.base = Some(mine[0].version.clone());
        newer.version = Hlc {
            millis: mine[0].version.millis + 1000,
            counter: 0,
            node: "dev_b".into(),
        };
        let mac_only = item("look:dark-mode", Scope::Os { os: Os::Macos }, 5);
        assert!(r.receive(vec![newer.clone(), mac_only]));
        // The older one was made without seeing mine, so it's kept as a conflict.
        assert_eq!(conflict::open(r.items()).len(), 1);
        assert_eq!(
            r.items()
                .iter()
                .filter(|i| !conflict::is_conflict(i))
                .count(),
            2
        );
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

    fn from(id: &str, v: i64, version: &Hlc, base: Option<&Hlc>) -> Item {
        let mut i = item(id, Scope::Everywhere, v);
        i.version = version.clone();
        i.base = base.cloned();
        i
    }

    fn stamp(millis: u64, node: &str) -> Hlc {
        Hlc {
            millis,
            counter: 0,
            node: node.into(),
        }
    }

    #[test]
    fn edits_record_the_version_they_replace() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let first = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        assert_eq!(first[0].base, None);
        let second = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 2)]);
        assert_eq!(second[0].base, Some(first[0].version.clone()));
    }

    #[test]
    fn a_change_made_without_seeing_mine_keeps_mine_as_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let shared = stamp(now_millis() - 60_000, "dev_c");
        assert!(r.receive(vec![from("look:dark-mode", 0, &shared, None)]));
        let mine = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        // dev_b changed it too, from the same starting point, a moment later.
        let theirs = from(
            "look:dark-mode",
            2,
            &stamp(now_millis() + 5_000, "dev_b"),
            Some(&shared),
        );
        assert!(r.receive(vec![theirs.clone()]));
        let open = conflict::open(r.items());
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].1.lost.version, mine[0].version);
        assert_eq!(open[0].1.won, theirs.version);
        // The record goes out to the other computers.
        assert!(r.pending().iter().any(|i| i.id == open[0].0.id));
        // Seeing the same thing again doesn't add another.
        r.receive(vec![theirs]);
        assert_eq!(conflict::open(r.items()).len(), 1);
    }

    #[test]
    fn a_later_change_that_saw_mine_is_not_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let mine = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        let theirs = from(
            "look:dark-mode",
            2,
            &stamp(now_millis() + 5_000, "dev_b"),
            Some(&mine[0].version),
        );
        r.receive(vec![theirs]);
        assert!(conflict::open(r.items()).is_empty());
    }

    #[test]
    fn an_older_change_that_loses_is_kept_too() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        let mine = r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        let theirs = from(
            "look:dark-mode",
            2,
            &stamp(mine[0].version.millis - 1, "dev_b"),
            None,
        );
        assert!(!r.receive(vec![theirs.clone()]));
        let open = conflict::open(r.items());
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].1.lost, theirs);
        assert_eq!(
            r.items()
                .iter()
                .find(|i| i.id == "look:dark-mode")
                .unwrap()
                .value["v"],
            1
        );
    }

    #[test]
    fn resolving_puts_the_other_version_back_and_settles_everywhere() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        let theirs = from(
            "look:dark-mode",
            2,
            &stamp(now_millis() + 5_000, "dev_b"),
            None,
        );
        r.receive(vec![theirs.clone()]);
        let record = conflict::open(r.items())[0].0.clone();
        let id = record.id.clone();
        let changed = r.resolve(&id, true).unwrap();
        assert!(conflict::open(r.items()).is_empty());
        let now = r.items().iter().find(|i| i.id == "look:dark-mode").unwrap();
        assert_eq!(now.value["v"], 1);
        assert_eq!(now.base, Some(theirs.version.clone()));
        assert!(changed.iter().any(|i| i.id == id && i.deleted));
        assert!(r.resolve(&id, true).is_err());

        // Another computer that noticed it sees it settled.
        let dir2 = tempfile::tempdir().unwrap();
        let mut other = Replica::open(dir2.path(), "dev_b").unwrap();
        other.receive(vec![record]);
        assert_eq!(conflict::open(other.items()).len(), 1);
        other.receive(r.items().to_vec());
        assert!(conflict::open(other.items()).is_empty());
    }

    #[test]
    fn deciding_an_item_settles_its_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Replica::open(dir.path(), "dev_a").unwrap();
        r.edit(vec![item("look:dark-mode", Scope::Everywhere, 1)]);
        r.receive(vec![from(
            "look:dark-mode",
            2,
            &stamp(now_millis() + 5_000, "dev_b"),
            None,
        )]);
        assert_eq!(r.settle(&[("app:other".into(), Scope::Everywhere)]), 0);
        assert_eq!(r.settle(&[("look:dark-mode".into(), Scope::Everywhere)]), 1);
        assert!(conflict::open(r.items()).is_empty());
    }
}
