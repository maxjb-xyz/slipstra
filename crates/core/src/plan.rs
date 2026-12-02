//! Plans: the steps that turn a machine's current state into the desired state.
//! Every Plan can be shown as a dry run before it is applied.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::profile::Item;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Add,
    Update,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub item_id: String,
    pub action: Action,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub steps: Vec<Step>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// Compare the desired effective items with what the machine has now.
/// Items match by id; an item counts as changed when its value or selected children differ.
pub fn diff(desired: &[&Item], current: &[&Item]) -> Plan {
    let cur: BTreeMap<&str, &Item> = current.iter().map(|i| (i.id.as_str(), *i)).collect();
    let want: BTreeMap<&str, &Item> = desired.iter().map(|i| (i.id.as_str(), *i)).collect();
    let mut steps = Vec::new();
    for (id, d) in &want {
        match cur.get(id) {
            None => steps.push(Step {
                item_id: id.to_string(),
                action: Action::Add,
            }),
            Some(c) if c.value != d.value || c.children != d.children => steps.push(Step {
                item_id: id.to_string(),
                action: Action::Update,
            }),
            Some(_) => {}
        }
    }
    for id in cur.keys().filter(|id| !want.contains_key(*id)) {
        steps.push(Step {
            item_id: id.to_string(),
            action: Action::Remove,
        });
    }
    Plan { steps }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Category, Scope};

    fn item(id: &str, v: i64) -> Item {
        let mut value = serde_json::Map::new();
        value.insert("v".into(), v.into());
        Item {
            id: id.into(),
            category: Category::App,
            scope: Scope::Everywhere,
            version: "1764615600000-0000-a".parse().unwrap(),
            base: None,
            deleted: false,
            excluded_on: vec![],
            children: None,
            value,
        }
    }

    #[test]
    fn diff_finds_add_update_remove() {
        let (a, b1, b2, c) = (
            item("app:a", 1),
            item("app:b", 1),
            item("app:b", 2),
            item("app:c", 1),
        );
        let plan = diff(&[&a, &b2], &[&b1, &c]);
        assert_eq!(
            plan.steps,
            vec![
                Step {
                    item_id: "app:a".into(),
                    action: Action::Add
                },
                Step {
                    item_id: "app:b".into(),
                    action: Action::Update
                },
                Step {
                    item_id: "app:c".into(),
                    action: Action::Remove
                },
            ]
        );
        assert!(diff(&[&a], &[&a]).is_empty());
    }
}
