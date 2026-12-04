//! Sync: keep a profile in step across the account's computers.
//!
//! The hub is a blind, ordered log (see `apps/api/src/protocol.ts`). Everything that needs
//! to understand items happens here, on the device:
//!
//! - Local edits get a hybrid-logical-clock stamp, are kept in the [`Replica`] and pushed,
//!   encrypted, to the hub. They stay pending until the hub acknowledges them, so edits made
//!   offline go out on the next connection.
//! - Ops from the hub are decrypted and merged: newest version wins per item and scope layer.
//!   When the merged profile changes, the agent applies it through the apply engine, which
//!   snapshots every step and can undo it.
//! - The connection reconnects with backoff. A pending or revoked device gets 401/403 and waits.

pub mod replica;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use slipstra_core::Item;
use slipstra_vault::{SealedOp, Vault};
use tokio::sync::{watch, Notify};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tracing::{info, warn};

pub use replica::Replica;

/// Largest ciphertext the hub accepts for one op (`apps/api/src/protocol.ts`).
pub const MAX_CIPHERTEXT: usize = 256 * 1024;
/// How often a quiet connection is checked (see `session`).
const HEARTBEAT: Duration = Duration::from_secs(25);

/// Keep one push message well under the WebSocket message limit of 1 MiB.
const MAX_BATCH_BYTES: usize = 768 * 1024;

/// The next pending edits to push, sealed, within the hub's limits. An item too big to ever
/// be accepted is dropped from the queue with a warning, so it can't block the edits after
/// it; it stays on this computer.
fn next_batch(vault: &Vault, replica: &Mutex<Replica>) -> (Vec<Item>, Vec<SealedOp>) {
    let mut r = lock(replica);
    let mut batch = Vec::new();
    let mut ops = Vec::new();
    let mut size = 0;
    let mut too_big = Vec::new();
    for item in r.pending() {
        let op = vault.seal(&item);
        if op.ciphertext.len() > MAX_CIPHERTEXT {
            warn!(item = %item.id, bytes = op.ciphertext.len(), "item too big to sync, dropped");
            too_big.push(item);
            continue;
        }
        if batch.len() == BATCH
            || (size + op.ciphertext.len() > MAX_BATCH_BYTES && !batch.is_empty())
        {
            break;
        }
        size += op.ciphertext.len();
        batch.push(item);
        ops.push(op);
    }
    if !too_big.is_empty() {
        r.pushed(&too_big);
        if let Err(e) = r.save() {
            warn!(error = %e, "couldn't save the replica");
        }
    }
    (batch, ops)
}

/// Ops per push, matching the hub's limit.
const BATCH: usize = 500;

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMessage<'a> {
    Push { ops: &'a [SealedOp] },
    Pull { since: u64 },
}

#[derive(Debug, Deserialize)]
struct StoredOp {
    #[serde(flatten)]
    op: SealedOp,
    seq: u64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMessage {
    Ack {
        accepted: u64,
        superseded: u64,
    },
    Ops {
        ops: Vec<StoredOp>,
        head: u64,
        more: bool,
    },
    SnapshotRequired {
        head: u64,
    },
    SnapshotRecorded {},
    Error {
        message: String,
    },
}

/// What the tray and app show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub connected: bool,
    pub pending: usize,
    pub last_error: Option<String>,
    pub last_synced_millis: Option<u64>,
}

pub struct Config {
    /// The API base, e.g. `https://api.example.com`.
    pub api_url: String,
    pub token: String,
}

/// Called with every item in the replica after other devices changed something.
pub type OnChange = Arc<dyn Fn(Vec<Item>) + Send + Sync>;

pub fn sync_url(api_url: &str) -> String {
    let base = api_url.trim_end_matches('/');
    let ws = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    };
    format!("{ws}/v1/sync")
}

enum Ended {
    /// The server refused this device (signed out or not approved yet).
    Refused(String),
    Lost(String),
}

/// Run sync until the task is dropped. `wake` is notified after local edits.
pub async fn run(
    cfg: Config,
    vault: Vault,
    replica: Arc<Mutex<Replica>>,
    on_change: OnChange,
    wake: Arc<Notify>,
    status: watch::Sender<Status>,
) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let started = std::time::Instant::now();
        let ended = session(&cfg, &vault, &replica, &on_change, &wake, &status).await;
        // A connection that lasted was a good one: the next drop retries at once again,
        // instead of waiting up to a minute while copies and changes pile up.
        if started.elapsed() > HEARTBEAT * 2 {
            backoff = Duration::from_secs(1);
        }
        let (msg, wait) = match ended {
            Ended::Refused(m) => (m, Duration::from_secs(60)),
            Ended::Lost(m) => (m, backoff),
        };
        warn!(error = %msg, retry_in = ?wait, "sync disconnected");
        status.send_modify(|s| {
            s.connected = false;
            s.last_error = Some(msg);
        });
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            // A local edit is a good moment to try again.
            _ = wake.notified() => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

fn lock(replica: &Mutex<Replica>) -> std::sync::MutexGuard<'_, Replica> {
    replica.lock().unwrap_or_else(|p| p.into_inner())
}

async fn session(
    cfg: &Config,
    vault: &Vault,
    replica: &Arc<Mutex<Replica>>,
    on_change: &OnChange,
    wake: &Notify,
    status: &watch::Sender<Status>,
) -> Ended {
    let mut req = match sync_url(&cfg.api_url).into_client_request() {
        Ok(r) => r,
        Err(e) => return Ended::Refused(format!("bad sync address: {e}")),
    };
    match HeaderValue::from_str(&format!("Bearer {}", cfg.token)) {
        Ok(v) => {
            req.headers_mut().insert("Authorization", v);
        }
        Err(_) => return Ended::Refused("bad device token".into()),
    }
    let ws = match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => ws,
        Err(tokio_tungstenite::tungstenite::Error::Http(res)) => {
            let code = res.status().as_u16();
            return if code == 401 || code == 403 {
                Ended::Refused(format!("the server refused this computer ({code})"))
            } else {
                Ended::Lost(format!("server answered {code}"))
            };
        }
        Err(e) => return Ended::Lost(e.to_string()),
    };
    info!("sync connected");
    let (mut tx, mut rx) = ws.split();
    status.send_modify(|s| {
        s.connected = true;
        s.last_error = None;
    });

    let send = |m: &ClientMessage| Message::text(serde_json::to_string(m).expect("serializes"));
    let cursor = lock(replica).cursor();
    if let Err(e) = tx.send(send(&ClientMessage::Pull { since: cursor })).await {
        return Ended::Lost(e.to_string());
    }
    // Items in the push awaiting its ack. The hub answers in order on one socket.
    let mut in_flight: Option<Vec<Item>> = None;
    // A pull every so often, which the hub always answers: it keeps the connection alive
    // through routers and proxies that drop quiet ones, and shows a dead connection within
    // a minute. Changes themselves arrive the moment they're pushed, not on this beat.
    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let mut last_heard = tokio::time::Instant::now();

    loop {
        // Push pending local edits when nothing is in flight.
        if in_flight.is_none() {
            let (batch, ops) = next_batch(vault, replica);
            let pending = lock(replica).pending().len();
            status.send_if_modified(|s| {
                let changed = s.pending != pending;
                s.pending = pending;
                changed
            });
            if !batch.is_empty() {
                if let Err(e) = tx.send(send(&ClientMessage::Push { ops: &ops })).await {
                    return Ended::Lost(e.to_string());
                }
                in_flight = Some(batch);
            }
        }

        let msg = tokio::select! {
            m = rx.next() => m,
            _ = wake.notified() => continue,
            _ = heartbeat.tick() => {
                if last_heard.elapsed() > HEARTBEAT * 2 {
                    return Ended::Lost("the connection went quiet".into());
                }
                let since = lock(replica).cursor();
                if let Err(e) = tx.send(send(&ClientMessage::Pull { since })).await {
                    return Ended::Lost(e.to_string());
                }
                continue;
            }
        };
        last_heard = tokio::time::Instant::now();
        let text = match msg {
            None => return Ended::Lost("connection closed".into()),
            Some(Err(e)) => return Ended::Lost(e.to_string()),
            Some(Ok(Message::Close(frame))) => {
                let reason = frame.map(|f| f.reason.to_string()).unwrap_or_default();
                return if reason.contains("signed out") {
                    Ended::Refused(reason)
                } else {
                    Ended::Lost(format!("closed by server {reason}"))
                };
            }
            Some(Ok(Message::Text(t))) => t,
            Some(Ok(_)) => continue,
        };
        let parsed: ServerMessage = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                warn!(error = %e, "unexpected message from the hub");
                continue;
            }
        };
        match parsed {
            ServerMessage::Ack {
                accepted,
                superseded,
            } => {
                let sent = in_flight.take().unwrap_or_default();
                let mut r = lock(replica);
                r.pushed(&sent);
                if let Err(e) = r.save() {
                    warn!(error = %e, "couldn't save sync state");
                }
                drop(r);
                info!(accepted, superseded, "pushed");
                status.send_modify(|s| s.last_synced_millis = Some(replica::now_millis()));
            }
            ServerMessage::Ops { ops, head, more } => {
                let received = ops.len();
                let (changed, items, pull_again, since) = {
                    let mut r = lock(replica);
                    let mut items = Vec::with_capacity(ops.len());
                    let mut max_seq = 0;
                    for stored in ops {
                        max_seq = max_seq.max(stored.seq);
                        match vault.open(&stored.op) {
                            Ok(item) => items.push(item),
                            // Skipped, not fatal: one bad op mustn't stop sync.
                            Err(e) => warn!(seq = stored.seq, error = %e, "couldn't open op"),
                        }
                    }
                    let changed = r.receive(items);
                    let pull_again = if received == 0 {
                        r.set_cursor(head);
                        false
                    } else {
                        r.set_cursor(max_seq);
                        more || head > r.cursor()
                    };
                    if let Err(e) = r.save() {
                        warn!(error = %e, "couldn't save sync state");
                    }
                    (changed, r.items().to_vec(), pull_again, r.cursor())
                };
                if changed {
                    on_change(items);
                }
                if pull_again {
                    if let Err(e) = tx.send(send(&ClientMessage::Pull { since })).await {
                        return Ended::Lost(e.to_string());
                    }
                } else {
                    status.send_modify(|s| s.last_synced_millis = Some(replica::now_millis()));
                }
            }
            ServerMessage::SnapshotRequired { head } => {
                // Compaction is built on the hub but not used in v1 (ADR 0001).
                warn!(
                    head,
                    "hub asked for a snapshot load, which this version can't do yet"
                );
            }
            ServerMessage::SnapshotRecorded {} => {}
            ServerMessage::Error { message } => {
                warn!(%message, "hub error");
                // A rejected push would otherwise wait for an ack forever.
                in_flight = None;
                status.send_modify(|s| s.last_error = Some(message));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, text_len: usize) -> Item {
        let mut value = serde_json::Map::new();
        value.insert("text".into(), "x".repeat(text_len).into());
        Item {
            id: id.into(),
            category: slipstra_core::Category::Setting,
            scope: slipstra_core::Scope::Everywhere,
            version: "1764615600000-0000-a".parse().unwrap(),
            base: None,
            deleted: false,
            excluded_on: vec![],
            children: None,
            value,
        }
    }

    #[test]
    fn batches_stay_within_limits_and_drop_items_too_big_to_sync() {
        let dir = tempfile::tempdir().unwrap();
        let replica = Mutex::new(Replica::open(dir.path(), "dev_a").unwrap());
        let vault = Vault::new(&slipstra_vault::ProfileKey::generate());
        lock(&replica).edit(vec![
            item("setting:a", 10),
            item("setting:huge", 300 * 1024),
            item("setting:b", 150 * 1024),
            item("setting:c", 150 * 1024),
            item("setting:d", 150 * 1024),
            item("setting:e", 150 * 1024),
        ]);
        let (batch, ops) = next_batch(&vault, &replica);
        let ids: Vec<&str> = batch.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["setting:a", "setting:b", "setting:c", "setting:d"]);
        assert!(ops.iter().map(|o| o.ciphertext.len()).sum::<usize>() <= MAX_BATCH_BYTES);
        // The huge one is out of the queue; the rest wait for the next push.
        let pending: Vec<String> = lock(&replica).pending().into_iter().map(|i| i.id).collect();
        assert_eq!(pending.len(), 5);
        assert!(!pending.contains(&"setting:huge".to_string()));
    }

    #[test]
    fn sync_url_switches_scheme() {
        assert_eq!(sync_url("https://api.x.com/"), "wss://api.x.com/v1/sync");
        assert_eq!(
            sync_url("http://127.0.0.1:8787"),
            "ws://127.0.0.1:8787/v1/sync"
        );
    }

    #[test]
    fn parses_hub_messages() {
        let m: ServerMessage = serde_json::from_str(
            r#"{"type":"ops","head":3,"more":false,"ops":[{"key":"aa","version":"1764615600000-0000-a","ciphertext":"x","seq":3,"deviceId":"dev_b"}]}"#,
        )
        .unwrap();
        assert!(
            matches!(m, ServerMessage::Ops { ref ops, head: 3, more: false } if ops[0].seq == 3)
        );
        let m: ServerMessage =
            serde_json::from_str(r#"{"type":"ack","accepted":1,"superseded":0,"head":1}"#).unwrap();
        assert!(matches!(m, ServerMessage::Ack { accepted: 1, .. }));
        assert_eq!(
            serde_json::to_string(&ClientMessage::Pull { since: 4 }).unwrap(),
            r#"{"type":"pull","since":4}"#
        );
    }
}
