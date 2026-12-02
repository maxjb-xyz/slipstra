//! Override layers and merging.
//!
//! The same item id can appear once per scope: everywhere, per OS, per device. On a given
//! machine the narrowest applicable scope wins. Between devices, each (id, scope) pair is
//! last-writer-wins by hybrid logical clock.

use std::collections::BTreeMap;

use crate::profile::{Item, Os, Scope};

/// The machine an effective view is computed for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceContext {
    pub device_id: String,
    pub os: Os,
}

impl DeviceContext {
    fn covers(&self, scope: &Scope) -> bool {
        match scope {
            Scope::Everywhere => true,
            Scope::Os { os } => *os == self.os,
            Scope::Device { device_id } => *device_id == self.device_id,
        }
    }
}

/// The items that should be present on `ctx`, one per id, sorted by id.
///
/// A deleted record drops out before the narrowest scope is picked, so deleting an OS or
/// device override falls back to the broader value. Items switched to "Not on this
/// computer" for this device (on the winning record) are left out.
pub fn effective<'a>(items: &'a [Item], ctx: &DeviceContext) -> Vec<&'a Item> {
    let mut winners: BTreeMap<&str, &Item> = BTreeMap::new();
    for item in items.iter().filter(|i| !i.deleted && ctx.covers(&i.scope)) {
        winners
            .entry(item.id.as_str())
            .and_modify(|cur| {
                let key = |i: &Item| (i.scope.specificity(), i.version.clone());
                if key(item) > key(cur) {
                    *cur = item;
                }
            })
            .or_insert(item);
    }
    winners
        .into_values()
        .filter(|i| !i.excluded_on.contains(&ctx.device_id))
        .collect()
}

/// A device-scoped record that keeps `item` off `device_id` without touching the shared
/// record, so edits to the item elsewhere can't undo it. `skip: false` removes the override.
pub fn skip_override(item: &Item, device_id: &str, skip: bool) -> Item {
    Item {
        id: item.id.clone(),
        category: item.category,
        scope: Scope::Device {
            device_id: device_id.to_string(),
        },
        version: item.version.clone(),
        base: None,
        deleted: !skip,
        excluded_on: vec![device_id.to_string()],
        children: None,
        value: serde_json::Map::new(),
    }
}

/// A device-scoped copy of `item` as it is on `device_id` now, so later changes from other
/// computers don't replace it there. Removed with `skip_override(item, device_id, false)`.
pub fn keep_override(item: &Item, device_id: &str) -> Item {
    Item {
        scope: Scope::Device {
            device_id: device_id.to_string(),
        },
        deleted: false,
        excluded_on: vec![],
        ..item.clone()
    }
}

/// Whether `items` hold a live "keep this computer as it is" override for `id` on `device_id`.
pub fn is_skipped(items: &[Item], id: &str, device_id: &str) -> bool {
    items.iter().any(|i| {
        i.id == id
            && !i.deleted
            && matches!(&i.scope, Scope::Device { device_id: d } if d == device_id)
            && i.excluded_on.iter().any(|d| d == device_id)
    })
}

/// Merge a remote change set into local items. For each (id, scope), the newer version wins;
/// the loser is returned so it can be kept in the Timeline.
pub fn merge(local: &mut Vec<Item>, remote: impl IntoIterator<Item = Item>) -> Vec<Item> {
    let mut replaced = Vec::new();
    for incoming in remote {
        match local
            .iter_mut()
            .find(|i| i.id == incoming.id && i.scope == incoming.scope)
        {
            Some(existing) if incoming.version > existing.version => {
                replaced.push(std::mem::replace(existing, incoming));
            }
            Some(_) => replaced.push(incoming),
            None => local.push(incoming),
        }
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Category;

    fn item(id: &str, scope: Scope, version: &str, v: i64) -> Item {
        let mut value = serde_json::Map::new();
        value.insert("v".into(), v.into());
        Item {
            id: id.into(),
            category: Category::Setting,
            scope,
            version: version.parse().unwrap(),
            base: None,
            deleted: false,
            excluded_on: vec![],
            children: None,
            value,
        }
    }

    fn ctx(os: Os) -> DeviceContext {
        DeviceContext {
            device_id: "laptop".into(),
            os,
        }
    }

    #[test]
    fn narrowest_scope_wins_even_if_older() {
        let items = vec![
            item("setting:x", Scope::Everywhere, "1764615609999-0000-a", 1),
            item(
                "setting:x",
                Scope::Os { os: Os::Macos },
                "1764615600000-0000-a",
                2,
            ),
            item(
                "setting:x",
                Scope::Device {
                    device_id: "laptop".into(),
                },
                "1764615600000-0000-a",
                3,
            ),
        ];
        assert_eq!(effective(&items, &ctx(Os::Macos))[0].value["v"], 3);
        let other = DeviceContext {
            device_id: "desktop".into(),
            os: Os::Macos,
        };
        assert_eq!(effective(&items, &other)[0].value["v"], 2);
        assert_eq!(effective(&items, &ctx(Os::Windows))[0].value["v"], 3);
        let win_desktop = DeviceContext {
            device_id: "desktop".into(),
            os: Os::Windows,
        };
        assert_eq!(effective(&items, &win_desktop)[0].value["v"], 1);
    }

    #[test]
    fn not_on_this_computer_and_deleted_are_hidden() {
        let mut a = item("app:steam", Scope::Everywhere, "1764615600000-0000-a", 1);
        a.excluded_on = vec!["laptop".into()];
        let mut b = item("app:old", Scope::Everywhere, "1764615600000-0000-a", 1);
        b.deleted = true;
        assert!(effective(&[a.clone(), b], &ctx(Os::Linux)).is_empty());
        let other = DeviceContext {
            device_id: "pc".into(),
            os: Os::Linux,
        };
        assert_eq!(effective(&[a], &other).len(), 1);
    }

    #[test]
    fn deleted_override_falls_back_and_skip_override_hides() {
        let laptop = ctx(Os::Linux);
        let base = item(
            "look:dark-mode",
            Scope::Everywhere,
            "1764615600000-0000-a",
            1,
        );
        let mut os = item(
            "look:dark-mode",
            Scope::Os { os: Os::Linux },
            "1764615600001-0000-a",
            2,
        );
        os.deleted = true;
        let items = vec![base.clone(), os];
        assert_eq!(effective(&items, &laptop)[0].value["v"], 1);

        let mut items = vec![base.clone(), skip_override(&base, &laptop.device_id, true)];
        assert!(effective(&items, &laptop).is_empty());
        assert!(is_skipped(&items, "look:dark-mode", &laptop.device_id));
        let pc = DeviceContext {
            device_id: "pc".into(),
            os: Os::Linux,
        };
        assert_eq!(effective(&items, &pc).len(), 1);

        // Pinned here at an older value: newer shared edits don't apply on this computer.
        let mut newer = base.clone();
        newer.version = "1764615600009-0000-b".parse().unwrap();
        newer.value.insert("v".into(), 9.into());
        let kept = vec![newer.clone(), keep_override(&base, &laptop.device_id)];
        assert_eq!(effective(&kept, &laptop)[0].value["v"], 1);
        assert_eq!(effective(&kept, &pc)[0].value["v"], 9);

        items[1] = skip_override(&base, &laptop.device_id, false);
        assert_eq!(effective(&items, &laptop).len(), 1);
        assert!(!is_skipped(&items, "look:dark-mode", &laptop.device_id));
    }

    #[test]
    fn merge_is_last_writer_wins_and_keeps_loser() {
        let mut local = vec![item(
            "setting:x",
            Scope::Everywhere,
            "1764615600000-0001-a",
            1,
        )];
        let lost = merge(
            &mut local,
            [item(
                "setting:x",
                Scope::Everywhere,
                "1764615600000-0002-b",
                2,
            )],
        );
        assert_eq!(local[0].value["v"], 2);
        assert_eq!(lost[0].value["v"], 1);

        let lost = merge(
            &mut local,
            [item(
                "setting:x",
                Scope::Everywhere,
                "1764615600000-0000-c",
                9,
            )],
        );
        assert_eq!(local[0].value["v"], 2, "older remote change must not win");
        assert_eq!(lost[0].value["v"], 9);
    }

    #[test]
    fn merge_is_order_independent() {
        let a = item("setting:x", Scope::Everywhere, "1764615600000-0001-a", 1);
        let b = item("setting:x", Scope::Everywhere, "1764615600000-0002-b", 2);
        let mut left = vec![a.clone()];
        merge(&mut left, [b.clone()]);
        let mut right = vec![b];
        merge(&mut right, [a]);
        assert_eq!(left, right);
    }
}
