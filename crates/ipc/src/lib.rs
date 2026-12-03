//! Local API between `slipstra-agent` and its clients.
//!
//! Each connection carries newline-delimited JSON: one [`Request`] in, one [`Response`] out.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use slipstra_core::Item;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

pub mod transport;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Ping,
    /// Wait until something the app shows has changed since `since` (a counter from an
    /// earlier answer, 0 at first), or up to about 25 seconds. Answers `Changed`.
    WaitForChange {
        since: u64,
    },
    Status,
    Scan,
    /// Dry run: what applying these items would change here.
    Plan {
        items: Vec<Item>,
    },
    /// Apply these items, all or nothing, and record it in the Timeline.
    Apply {
        items: Vec<Item>,
        source: String,
    },
    /// Timeline entries, newest first.
    Timeline {
        limit: Option<usize>,
    },
    /// Undo a Timeline entry; `None` means the newest change that can be undone.
    Undo {
        entry_id: Option<String>,
    },
    /// Email a sign-in code.
    SignInStart {
        api_url: String,
        email: String,
    },
    /// Enter the code; the first computer creates the account and vault.
    SignInFinish {
        api_url: String,
        email: String,
        code: String,
        device_name: String,
    },
    /// This computer's account state, refreshed from the server when reachable.
    Account,
    /// Computers on the account.
    Devices,
    /// Approve a waiting computer with the approval code it shows.
    ApproveDevice {
        device_id: String,
        code: String,
    },
    RevokeDevice {
        device_id: String,
    },
    /// Approve this computer with the recovery code.
    Recover {
        code: String,
    },
    SignOut,
    /// Change synced items from this computer: stamped, pushed to the other computers and
    /// applied here.
    Edit {
        items: Vec<Item>,
    },
    /// Start or stop syncing things found on this computer. They're already here, so they're
    /// stamped and pushed to the other computers but nothing is applied here and the Timeline
    /// gets no entry for them.
    SyncFromHere {
        items: Vec<Item>,
    },
    /// Sync connection state and the synced profile.
    SyncStatus,
    /// What on this computer can be synced, each marked if it's synced already.
    Share,
    /// Keep synced items off this computer (`skip: true`), or sync them here again.
    Skip {
        item_ids: Vec<String>,
        skip: bool,
    },
    /// Clipboard history, newest first, and whether clipboard sync is on.
    Clipboard {
        limit: Option<usize>,
    },
    /// Turn clipboard sync on or off on every computer.
    ClipboardSync {
        enabled: bool,
    },
    /// Put a history entry back on this computer's clipboard.
    ClipboardCopy {
        id: String,
    },
    /// An image entry's picture.
    ClipboardImage {
        id: String,
    },
    /// Delete history entries everywhere; an empty list deletes them all.
    ClipboardDelete {
        ids: Vec<String>,
    },
    /// Finish any change in progress, save sync state and stop taking changes, ahead of
    /// being stopped for an update. Used by `slipstra-agent deploy`.
    Shutdown,
    /// Changes two computers made at once, newest first.
    Conflicts,
    /// App updates the package managers offer for catalog apps installed here.
    Updates,
    /// Update one app safely: snapshot its version, update, check it opens, and put it back
    /// if it doesn't. Answers with the Timeline entry.
    UpdateApp {
        app: String,
    },
    /// The Move of a new computer: whether it's waiting for review, the dry run, progress.
    Move,
    /// Start the Move: keep `skip` item ids off this computer, and install each chosen
    /// catalog app (`(item id, app id)`) instead of an app with no match here.
    MoveStart {
        #[serde(default)]
        skip: Vec<String>,
        #[serde(default)]
        choose: Vec<(String, String)>,
    },
    /// The person checked a generated catalog match (that `package` under `manager`, e.g.
    /// `winget`, is the app `app`): it installs on this computer from now on.
    ConfirmMatch {
        app: String,
        manager: String,
        package: String,
    },
    /// Settle a conflict on every computer: keep what won, or use the other version.
    ResolveConflict {
        id: String,
        use_other: bool,
    },
    /// What's left to do here after a Move: sign-ins, the default browser, failed steps.
    Brief,
    /// A brief task's button: open the app, or bring up the default browser prompt.
    BriefAct {
        id: String,
    },
    /// Mark a brief task done (or not); with no id, close the Move's list.
    BriefMark {
        #[serde(default)]
        id: Option<String>,
        #[serde(default = "yes")]
        done: bool,
    },
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Pong {
        version: String,
    },
    Changed {
        seq: u64,
    },
    Status {
        sync: SyncState,
        uptime_secs: u64,
    },
    Scan {
        report: serde_json::Value,
    },
    /// `slipstra_apply::PlannedStep` list.
    Plan {
        steps: serde_json::Value,
    },
    /// A `slipstra_apply::Entry`.
    Entry {
        entry: serde_json::Value,
    },
    Timeline {
        entries: serde_json::Value,
    },
    /// `slipstra_account::SignedIn`, including the recovery code for a new account.
    SignedIn {
        result: serde_json::Value,
    },
    /// `slipstra_account::AccountState`, or null when signed out.
    Account {
        state: serde_json::Value,
    },
    Devices {
        devices: serde_json::Value,
    },
    /// `slipstra_account::Revoked`: a new recovery code when the profile key changed.
    Revoked {
        result: serde_json::Value,
    },
    Sync {
        status: serde_json::Value,
        items: serde_json::Value,
        /// This computer's id in device-scoped items.
        #[serde(default)]
        device_id: String,
    },
    Clipboard {
        enabled: bool,
        /// Whether this computer's clipboard can be watched.
        available: bool,
        /// History items, newest first.
        entries: serde_json::Value,
    },
    /// A PNG, base64.
    Image {
        png_base64: String,
    },
    /// Open conflicts: each `slipstra_core::conflict::Conflict` with its record `id` and the
    /// item's `current` version.
    Conflicts {
        conflicts: serde_json::Value,
    },
    /// `slipstra_apply::appliers::update::AppUpdate` list.
    Updates {
        updates: serde_json::Value,
    },
    /// `{ stage, progress, steps, choices }`, see the agent's `moving` module.
    Move {
        overview: serde_json::Value,
    },
    /// `{ tasks, open }`, see the agent's `brief` module.
    Brief {
        brief: serde_json::Value,
    },
    /// `slipstra_scan::share::Candidate` list.
    Share {
        candidates: serde_json::Value,
    },
    Ok,
    Error {
        message: String,
    },
}

/// What the tray/menu-bar icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    InSync,
    Syncing,
    Paused,
    SignedOut,
}

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad message: {0}")]
    Json(#[from] serde_json::Error),
    #[error("connection closed")]
    Closed,
}

/// Where the agent listens for this user.
pub fn endpoint() -> PathBuf {
    transport::default_endpoint()
}

/// Write one message as a JSON line.
pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(
    w: &mut W,
    msg: &T,
) -> Result<(), IpcError> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await?;
    Ok(())
}

/// Read one JSON line.
pub async fn read_msg<R: AsyncRead + Unpin, T: for<'de> Deserialize<'de>>(
    r: &mut BufReader<R>,
) -> Result<T, IpcError> {
    let mut line = String::new();
    if r.read_line(&mut line).await? == 0 {
        return Err(IpcError::Closed);
    }
    Ok(serde_json::from_str(&line)?)
}

/// Send one request to the agent and wait for its response.
pub async fn call(req: &Request) -> Result<Response, IpcError> {
    let stream = transport::connect(&endpoint()).await?;
    let (r, mut w) = tokio::io::split(stream);
    write_msg(&mut w, req).await?;
    read_msg(&mut BufReader::new(r)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn round_trips_over_a_duplex_stream() {
        let (a, b) = tokio::io::duplex(1024);
        let (ar, mut aw) = tokio::io::split(a);
        let (br, mut bw) = tokio::io::split(b);
        write_msg(&mut aw, &Request::Status).await.unwrap();
        let got: Request = read_msg(&mut BufReader::new(br)).await.unwrap();
        assert_eq!(got, Request::Status);
        write_msg(
            &mut bw,
            &Response::Pong {
                version: "0".into(),
            },
        )
        .await
        .unwrap();
        let resp: Response = read_msg(&mut BufReader::new(ar)).await.unwrap();
        assert!(matches!(resp, Response::Pong { .. }));
    }

    #[test]
    fn wire_format_is_tagged() {
        assert_eq!(
            serde_json::to_string(&Request::Ping).unwrap(),
            r#"{"type":"ping"}"#
        );
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::transport::{same_user, Listener};

    #[tokio::test]
    async fn accepts_same_user_over_the_socket() {
        let dir = std::env::temp_dir().join(format!("slipstra-ipc-test-{}", std::process::id()));
        let path = dir.join("agent.sock");
        let mut listener = Listener::bind(&path).unwrap();
        let client = tokio::spawn({
            let path = path.clone();
            async move { tokio::net::UnixStream::connect(&path).await.unwrap() }
        });
        let server_side = listener.accept().await.unwrap();
        assert!(same_user(&server_side));
        client.await.unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
