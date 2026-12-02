# Slipstra

Your setup, on every computer.

Slipstra keeps your apps, settings, extensions, look, files and developer environment in sync across Windows, macOS and Linux, and moves your whole setup to a new computer in one step. A web console lets businesses and MSPs provision, migrate and monitor company machines.

## Repository layout

| Path               | What it is                                                            |
| ------------------ | --------------------------------------------------------------------- |
| `crates/core`      | Profile model, hybrid logical clocks, override layers, plans          |
| `crates/scan`      | Per-OS scanners                                                       |
| `crates/ipc`       | Local API between the agent and its clients                           |
| `crates/agent`     | `slipstra-agent`, the always-on background service                    |
| `crates/cli`       | `slipstra` command-line tool                                          |
| `crates/catalog`   | Loads and validates the cross-OS app catalog                          |
| `crates/vault`     | Personal vault: item encryption, item keys, device approval, recovery |
| `crates/account`   | Sign-in, device approval and key storage on the device                |
| `crates/sync`      | Sync client: local replica, merge, encrypted push and pull            |
| `crates/clipboard` | Clipboard watching per OS and the clipboard history rules             |
| `crates/apply`     | Apply engine: dry run, snapshots, rollback, Timeline, undo            |
| `apps/desktop`     | Desktop app (Tauri 2, React)                                          |
| `apps/api`         | Cloudflare Worker API and the per-account `SyncHub` Durable Object    |
| `packages/schema`  | Profile JSON Schema (source of truth) and TypeScript types            |
| `packages/ui`      | Design tokens and shared UI                                           |
| `catalog`          | Cross-OS app mapping data                                             |
| `docs/adr`         | Architecture decisions                                                |

## Development

Requirements: Rust (stable), Node 22, pnpm 10. On Linux, Tauri also needs `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev`.

```sh
pnpm install
pnpm --filter @slipstra/desktop build   # the Tauri crate embeds the built UI
cargo test --workspace
pnpm -r test

cargo run -p slipstra-cli -- scan        # scan this computer
cargo run -p slipstra-agent              # run the agent; then `cargo run -p slipstra-cli -- status`
cargo run -p slipstra-agent -- install   # start at login (launchd, systemd --user, Task Scheduler)
cargo run -p slipstra-agent -- uninstall
cargo run -p slipstra-agent -- deploy    # replace the running agent with this build, gracefully (what the app does after an update)
cargo run -p slipstra-cli -- plan profile.json    # dry run (agent must be running)
cargo run -p slipstra-cli -- apply profile.json   # apply; every change is snapshotted
cargo run -p slipstra-cli -- timeline
cargo run -p slipstra-cli -- undo
cargo run -p slipstra-cli -- signin you@example.com   # then: account, devices, approve <id>, recover, signout
cargo run -p slipstra-cli -- edit items.json     # change synced items; applied here and on your other computers
cargo run -p slipstra-cli -- clipboard on         # clipboard history (text and images) between your computers (off by default); `clipboard`, `copy 2`, `clear`
cargo run -p slipstra-cli -- skip dev:note        # keep this computer as it is for an item; `resume` syncs it here again
cargo run -p slipstra-cli -- share               # what on this computer can be synced (apps, look, extensions, dotfiles); `share --all`, `share <id>`, `share --stop <id>`
cargo run -p slipstra-cli -- sync
cargo run -p slipstra-cli -- conflicts           # changes two computers made at once; `conflicts keep 1` or `conflicts use 1`
pnpm --filter @slipstra/desktop tauri dev
pnpm --filter @slipstra/api dev          # local Worker + Durable Object
```

Local sign-in: apply the D1 migrations once, then print codes to the log instead of emailing them.

```sh
cd apps/api
pnpm exec wrangler d1 migrations apply slipstra --local
pnpm exec wrangler dev --var DEV_LOG_EMAIL_CODES:true   # agents use SLIPSTRA_API_URL=http://127.0.0.1:8787
```

Releases and self-updates: see [docs/releasing.md](docs/releasing.md) and ADR 0007.
