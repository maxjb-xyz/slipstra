# ADR 0001: Architecture and stack

Status: accepted, 2026-12-01 (revised the same day after outside review)

## Decision

- One Rust **agent** (`crates/agent`) runs on every device as a **user-level** service (launchd LaunchAgent, `systemd --user`, Windows logon task) and owns every read and write of the machine: scan, plan/apply, snapshots, sync, encryption. Running as the user gives it the clipboard, keychain and GUI session. Anything that needs admin rights (system-wide installs, MDM policy) goes through a small, separately signed helper elevated on demand.
- The **desktop app** (Tauri 2 + React, `apps/desktop`) and the **CLI** talk to the agent over a local API (`crates/ipc`): a Unix socket with 0600 permissions and a peer-credential check, or a named pipe that rejects remote clients.
- The **cloud** runs on Cloudflare: Workers (TypeScript, Hono) for the API, one **Durable Object per account** (`SyncHub`), R2 for encrypted blobs, D1 for global metadata, Queues and Workflows for jobs.
- The **Profile schema** (`packages/schema/profile.schema.json`) is the source of truth. Rust and TypeScript types mirror it and are tested against the same fixture.

## The agent is smart, the hub is blind

All merging, conflict handling and override resolution (everywhere / OS / device layers) happens in the Rust agent (`slipstra-core`). The `SyncHub` never decrypts anything. It is a strictly ordered, append-only log of opaque encrypted ops, each carrying:

- `key`: HMAC(profile key, item id + scope layer), computed on the device;
- `version`: the hybrid logical clock stamp, in plaintext;
- `ciphertext`.

With only those, the hub can do blind last-writer-wins per key: it rejects ops older than what it holds and deletes the op a newer one supersedes, so the log holds at most one op per item.

## Log compaction

A device periodically uploads an encrypted snapshot of the full state to R2 and sends the hub the snapshot's sequence number. The hub records it and deletes every op at or below that number. A device further behind than the snapshot gets `snapshot_required`, loads the snapshot from R2, then pulls the rest of the log. New-machine restores therefore download one snapshot plus a short tail.

## Transport

- Small changes (settings, app lists, extensions, look, clipboard) always go through the hub.
- Large items (files, fonts, wallpapers, game saves) are split into encrypted, content-addressed chunks so only changed chunks move. The hub carries the manifest. Chunks go:
  1. directly over the local network when both devices are on the same LAN (mDNS discovery), otherwise
  2. through R2 store-and-forward (R2 has no egress fees and works behind strict firewalls).
- Internet peer-to-peer and TURN relays are deliberately out of scope for v1. Revisit only if users actively sync multi-gigabyte files where R2 latency is a real bottleneck.
