# ADR 0004: Sync client

Status: accepted, 2026-12-01.

The agent keeps a local **replica** of the profile: every item on every scope layer, the hybrid logical clock, the last hub sequence number read, and the local edits not yet acknowledged. It's stored per account in `sync/<account id>/replica.json`.

## Flow

- **Local edit**: stamp with the clock, keep it in the replica, mark it pending, apply it here through the apply engine, then push it encrypted. Pending edits survive restarts and go out on the next connection.
- **Push**: one batch (up to 500 ops) in flight at a time. The hub answers in order on one socket, so the next ack belongs to that batch. Edits made after the batch was sent stay pending.
- **Pull**: on connect, after every `ops` message (including broadcasts, to close any gap), and every five minutes as a safety net. An empty page moves the cursor to the hub's head.
- **Merge**: newest version wins per item and scope layer. The device observes every stamp it receives, so its next edit sorts after it.
- **Apply**: when the merged profile changes, the agent applies this computer's effective view through the engine (source `sync`). Each change gets snapshots and a Timeline entry, like any other apply.
- **Reconnect**: backoff from 1 s to 60 s. A 401/403 (pending or revoked device) waits 60 s. The agent starts sync once the computer is approved and holds the profile key, and stops it on sign-out.

## Sharing this computer's setup

`Share` turns a scan into candidates, and choosing one is an ordinary edit:

- **Apps** that match the catalog (by name or alias) and have a package Slipstra can install on this OS: `app:<catalog id>`, scoped to this OS.
- **Light or dark mode**: `look:dark-mode`, everywhere.
- **Chrome extensions** installed from the Web Store: `extension:chrome:<id>`, everywhere. They're added through Chrome's external extensions (a JSON file on macOS, an `HKCU` key on Windows); Chrome installs them on its next start and asks the person to turn them on. Linux needs a system folder, so it waits for the elevated helper.

Stopping an item marks it deleted. Like every removal, it stops syncing and never uninstalls.

## Keep this computer as it is

A per-computer override is its own device-scoped record, so edits to the shared item on other computers can't overwrite it:

- **Keep**: an item that's applied here is pinned with a device-scoped copy of its current value. An item that isn't here gets a device-scoped record with `excludedOn: [this device]`, so it stays off.
- **Sync here again**: the device-scoped record is marked deleted. A deleted record drops out before the narrowest scope is picked, so the shared value applies again.
- **Undo**: undoing a change also keeps the items it put back, pinned at their earlier value (or kept off if the undo removed them). Without this, the next synced change would re-apply what was undone.

## Known gaps

- Conflicting edits are resolved by last writer wins. The losing version isn't shown to the person yet.
- Snapshots and log compaction are built on the hub but unused, as decided for v1.
