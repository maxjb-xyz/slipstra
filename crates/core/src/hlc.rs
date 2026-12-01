//! Hybrid logical clocks. Stamps sort lexicographically in causal order, so "newest change
//! wins" works even when device wall clocks drift.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HlcError {
    #[error("malformed clock stamp: {0}")]
    Malformed(String),
}

/// `<13-digit millis>-<4-digit counter>-<node>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Hlc {
    pub millis: u64,
    pub counter: u16,
    pub node: String,
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:013}-{:04}-{}", self.millis, self.counter, self.node)
    }
}

impl FromStr for Hlc {
    type Err = HlcError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || HlcError::Malformed(s.to_string());
        let mut parts = s.splitn(3, '-');
        let millis = parts.next().filter(|p| p.len() == 13).ok_or_else(bad)?;
        let counter = parts.next().filter(|p| p.len() == 4).ok_or_else(bad)?;
        let node = parts.next().filter(|p| !p.is_empty()).ok_or_else(bad)?;
        if !node
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(bad());
        }
        Ok(Hlc {
            millis: millis.parse().map_err(|_| bad())?,
            counter: counter.parse().map_err(|_| bad())?,
            node: node.to_string(),
        })
    }
}

impl Serialize for Hlc {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Hlc {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Issues monotonic stamps for one node.
#[derive(Debug, Clone)]
pub struct HlcClock {
    node: String,
    last: Option<Hlc>,
}

impl HlcClock {
    pub fn new(node: impl Into<String>) -> Self {
        Self {
            node: node.into(),
            last: None,
        }
    }

    /// Resume a clock from its last stamp, so stamps stay monotonic across restarts.
    pub fn resume(node: impl Into<String>, last: Option<Hlc>) -> Self {
        Self {
            node: node.into(),
            last,
        }
    }

    pub fn last(&self) -> Option<&Hlc> {
        self.last.as_ref()
    }

    /// Stamp a local event at wall-clock time `now_millis`.
    pub fn tick(&mut self, now_millis: u64) -> Hlc {
        let next = match &self.last {
            Some(last) if last.millis >= now_millis => Hlc {
                millis: last.millis,
                counter: last.counter.saturating_add(1),
                node: self.node.clone(),
            },
            _ => Hlc {
                millis: now_millis,
                counter: 0,
                node: self.node.clone(),
            },
        };
        self.last = Some(next.clone());
        next
    }

    /// Fold in a stamp received from another device so later local stamps sort after it.
    pub fn observe(&mut self, remote: &Hlc, now_millis: u64) -> Hlc {
        let base = self
            .last
            .as_ref()
            .map(|l| l.millis)
            .unwrap_or(0)
            .max(remote.millis);
        let next = if now_millis > base {
            Hlc {
                millis: now_millis,
                counter: 0,
                node: self.node.clone(),
            }
        } else {
            let local_counter = self
                .last
                .as_ref()
                .filter(|l| l.millis == base)
                .map(|l| l.counter);
            let remote_counter = (remote.millis == base).then_some(remote.counter);
            let counter = local_counter.max(remote_counter).unwrap_or(0);
            Hlc {
                millis: base,
                counter: counter.saturating_add(1),
                node: self.node.clone(),
            }
        };
        self.last = Some(next.clone());
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_and_parse_round_trip() {
        let h: Hlc = "1764615600000-0042-laptop".parse().unwrap();
        assert_eq!(h.counter, 42);
        assert_eq!(h.to_string(), "1764615600000-0042-laptop");
    }

    #[test]
    fn rejects_malformed() {
        assert!("123-0000-x".parse::<Hlc>().is_err());
        assert!("1764615600000-0000-".parse::<Hlc>().is_err());
        assert!("1764615600000-0000-a b".parse::<Hlc>().is_err());
    }

    #[test]
    fn string_order_matches_struct_order() {
        let a: Hlc = "1764615600000-0009-a".parse().unwrap();
        let b: Hlc = "1764615600000-0010-a".parse().unwrap();
        assert!(a < b);
        assert!(a.to_string() < b.to_string());
    }

    #[test]
    fn tick_is_monotonic_when_wall_clock_goes_back() {
        let mut c = HlcClock::new("a");
        let first = c.tick(1_000);
        let second = c.tick(900);
        assert!(second > first);
    }

    #[test]
    fn observe_moves_past_remote() {
        let mut c = HlcClock::new("a");
        c.tick(1_000);
        let remote = Hlc {
            millis: 5_000,
            counter: 3,
            node: "b".into(),
        };
        let merged = c.observe(&remote, 2_000);
        assert!(merged > remote);
        assert!(c.tick(2_000) > merged);
    }
}
