//! Conflicts: two computers changed the same item at once.
//!
//! Every edit carries `base`, the version it replaced as its computer knew it. When an edit
//! arrives whose base is older than the version it replaces (or the reverse), neither
//! computer saw the other's change. The newest still wins, so every computer ends up the
//! same; the losing version is kept in a conflict record so the person can pick it instead.
//!
//! A conflict record is a synced item of its own (`conflict:<hash>`), so every computer
//! shows it and settling it anywhere settles it everywhere. Settling marks it deleted.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::hlc::Hlc;
use crate::profile::{Category, Item, Scope};

pub const PREFIX: &str = "conflict:";

pub fn is_conflict(item: &Item) -> bool {
    item.category == Category::Conflict || item.id.starts_with(PREFIX)
}

/// Whether two versions of an item hold the same thing, so picking either changes nothing.
pub fn same_content(a: &Item, b: &Item) -> bool {
    a.deleted == b.deleted
        && (a.deleted || (a.value == b.value && a.children == b.children))
        && a.excluded_on == b.excluded_on
}

/// Items that can't conflict in a way worth showing.
fn tracked(item: &Item) -> bool {
    !is_conflict(item) && item.category != Category::Clipboard
}

/// Whether `newer` was made without seeing `older`, and they differ.
pub fn clashes(newer: &Item, older: &Item) -> bool {
    tracked(newer)
        && newer.base.as_ref().map_or(true, |b| *b < older.version)
        && !same_content(newer, older)
}

/// What a conflict record holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub item_id: String,
    pub scope: Scope,
    /// The version that was replaced, in full.
    pub lost: Item,
    /// The version that won when the conflict was found.
    pub won: Hlc,
    /// The computer that noticed it.
    pub found_on: String,
    pub found_at_millis: u64,
}

/// The record id for one losing version: the same on every computer that notices it.
pub fn record_id(lost: &Item) -> String {
    let scope = serde_json::to_string(&lost.scope).unwrap_or_default();
    let digest = Sha256::digest(format!("{}\0{}\0{}", lost.id, scope, lost.version).as_bytes());
    let hex: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    format!("{PREFIX}{hex}")
}

/// A new conflict record for `lost`, replaced by `won`. Sync stamps its version.
pub fn record(lost: &Item, won: &Hlc, found_on: &str, now_millis: u64) -> Item {
    let c = Conflict {
        item_id: lost.id.clone(),
        scope: lost.scope.clone(),
        lost: lost.clone(),
        won: won.clone(),
        found_on: found_on.to_string(),
        found_at_millis: now_millis,
    };
    let value = match serde_json::to_value(c) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    Item {
        id: record_id(lost),
        category: Category::Conflict,
        scope: Scope::Everywhere,
        version: won.clone(),
        base: None,
        deleted: false,
        excluded_on: vec![],
        children: None,
        value,
    }
}

/// The conflict a live record holds.
pub fn parse(record: &Item) -> Option<Conflict> {
    if record.deleted || !is_conflict(record) {
        return None;
    }
    serde_json::from_value(Value::Object(record.value.clone())).ok()
}

/// Open conflicts, newest first, with their record ids.
pub fn open(items: &[Item]) -> Vec<(&Item, Conflict)> {
    let mut out: Vec<(&Item, Conflict)> = items
        .iter()
        .filter_map(|i| parse(i).map(|c| (i, c)))
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.1.found_at_millis));
    out
}

/// The record marking a conflict settled.
pub fn settled(record: &Item) -> Item {
    Item {
        deleted: true,
        value: Map::new(),
        children: None,
        ..record.clone()
    }
}

/// The edit that puts the losing version back, made on top of `current`.
pub fn restore(lost: &Item, current: Option<&Item>) -> Item {
    Item {
        base: current.map(|c| c.version.clone()),
        version: current.map_or_else(|| lost.version.clone(), |c| c.version.clone()),
        ..lost.clone()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn item(version: &str, base: Option<&str>, v: Value) -> Item {
        Item {
            id: "look:dark-mode".into(),
            category: Category::Look,
            scope: Scope::Everywhere,
            version: version.parse().unwrap(),
            base: base.map(|b| b.parse().unwrap()),
            deleted: false,
            excluded_on: vec![],
            children: None,
            value: v.as_object().unwrap().clone(),
        }
    }

    #[test]
    fn clashes_only_when_unseen_and_different() {
        let a = item("1764615600000-0000-a", None, json!({"dark": true}));
        let after_a = item(
            "1764615601000-0000-b",
            Some("1764615600000-0000-a"),
            json!({"dark": false}),
        );
        assert!(!clashes(&after_a, &a), "b saw a's change");
        let blind = item(
            "1764615601000-0000-b",
            Some("1764615500000-0000-c"),
            json!({"dark": false}),
        );
        assert!(clashes(&blind, &a));
        let same = item(
            "1764615601000-0000-b",
            Some("1764615500000-0000-c"),
            json!({"dark": true}),
        );
        assert!(!clashes(&same, &a), "both picked the same thing");
        let mut clip = blind.clone();
        clip.category = Category::Clipboard;
        assert!(!clashes(&clip, &a));
    }

    #[test]
    fn records_round_trip_and_share_one_id_per_lost_version() {
        let lost = item("1764615600000-0000-a", None, json!({"dark": true}));
        let won: Hlc = "1764615601000-0000-b".parse().unwrap();
        let r1 = record(&lost, &won, "dev_a", 1);
        let r2 = record(&lost, &won, "dev_b", 2);
        assert_eq!(r1.id, r2.id);
        assert!(r1.id.starts_with(PREFIX));
        let c = parse(&r1).unwrap();
        assert_eq!(c.lost, lost);
        assert_eq!(c.won, won);
        assert!(parse(&settled(&r1)).is_none());
        assert_eq!(open(&[r1.clone(), settled(&r2)]).len(), 1);
    }

    #[test]
    fn restoring_builds_on_the_current_version() {
        let lost = item("1764615600000-0000-a", None, json!({"dark": true}));
        let current = item(
            "1764615601000-0000-b",
            Some("1764615500000-0000-c"),
            json!({"dark": false}),
        );
        let back = restore(&lost, Some(&current));
        assert_eq!(back.value, lost.value);
        assert_eq!(back.base, Some(current.version));
    }
}
