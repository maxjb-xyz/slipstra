# ADR 0001: Architecture and stack

Status: accepted, 2026-12-01

## Decision

- One Rust **agent** (`crates/agent`) runs on every device as a user-level service and owns every read and write of the machine: scan, plan/apply, snapshots, sync. The desktop app and CLI talk to it over a local API (`crates/ipc`).
- The **desktop app** is Tauri 2 with a React + TypeScript UI (`apps/desktop`).
- The **cloud** runs on Cloudflare: Workers (TypeScript, Hono) for the API, one **Durable Object per account** (`SyncHub`) as the sync hub with its built-in SQLite and hibernating WebSockets, R2 for encrypted blobs, D1 for global metadata, Queues and Workflows for jobs.
- **Peer-to-peer** transfer (LAN and hole-punched) uses iroh inside the agent; its relay runs on Cloudflare Containers or a small VM.
- The **Profile schema** (`packages/schema/profile.schema.json`) is the source of truth. Rust and TypeScript types mirror it and are tested against the same fixture.

## Core model

A Profile is a set of small keyed items. Each item has a scope (everywhere, one OS, one device) and a hybrid-logical-clock version. On a machine, the narrowest scope wins; between machines, each (id, scope) is last-writer-wins and the losing value is kept for the Timeline. Comparing the desired items with the machine produces a Plan that can be shown as a dry run, applied with a snapshot first, and undone.

See the plan document for the phase order.
