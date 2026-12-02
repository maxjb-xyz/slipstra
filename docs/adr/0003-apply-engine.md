# ADR 0003: Local apply engine

Status: accepted, 2026-12-01.

Every change Slipstra makes to a computer, whether it comes from sync, a Move or the command line, goes through one engine in the agent (`crates/apply`). It ships before sync, so sync can only ever change a machine in ways that can be shown first and undone.

## Rules

- **Dry run first.** A plan lists each step in plain words, and says which steps will be skipped and why (wrong OS, needs admin, package manager missing, not supported yet).
- **Snapshot before every step.** Each applier captures the state it is about to change, and the snapshot is saved in the Timeline.
- **All or nothing.** If a step fails, the steps already done are restored in reverse order. Later steps are recorded as not run.
- **Undo newest first.** Only the newest applied change that hasn't been undone can be undone, so snapshots are never restored out of order.
- **Only remove what Slipstra applied.** The engine diffs desired items against its own applied state, never against a full scan. A program or file Slipstra didn't put there is never removed. Since PR #9, stopping a file's sync also leaves the file in place, like apps and look; only undo takes away a file Slipstra wrote.
- **Removing an app or look item stops syncing it.** It doesn't uninstall the app or flip the theme. Undo is the only way an install is reversed, and only when Slipstra did the install.
- **Refuse what can't be undone.** File changes are limited to the home folder, and files over 8 MiB are refused because the snapshot would be too large.

## Storage

The Timeline is plain JSON in the agent's data folder (`%LOCALAPPDATA%\Slipstra`, `~/Library/Application Support/Slipstra`, `~/.local/share/slipstra`): one file per entry plus `applied.json`. Writes go to a temporary file and are renamed into place. There is no retention limit yet.

## Appliers in this release

| Applier    | Items                                                                                 | How                                                                                                                                              |
| ---------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| file       | `file:`, `app_config:`, `dev:` items with `path` and `content` or `chunks` (ADR 0006) | Atomic write in the home folder                                                                                                                  |
| look       | `look:dark-mode`                                                                      | gsettings (GNOME), System Events (macOS, asks permission once), registry (Windows)                                                               |
| package    | `app:<catalog id>`                                                                    | winget, Homebrew, Flatpak per user, apt and snap through the elevated helper (ADR 0009); the catalog's alternative where the app has no package. |
| app-config | `app_config:<app>:<file>` with `content` or `chunks`                                  | The catalog's path for this OS (first whose folder exists), then as for file                                                                     |
| setting    | `setting:<id>`                                                                        | `slipstra_scan::settings` table: registry (Windows), `defaults` (macOS), gsettings (Linux)                                                       |
| extension  | `extension:chrome:<id>`                                                               | Chrome's external extensions (JSON file on macOS, `HKCU` key on Windows)                                                                         |
| steam      | `steam:<app id>`                                                                      | Opens Steam's `steam://install/<id>` dialog; installed games are left alone; never uninstalls                                                    |
| bookmarks  | `bookmarks:chrome`, `edge`, `brave`                                                   | Replaces the main profile's `Bookmarks` file without sync metadata or checksum; waits while the browser is open                                  |
| font       | `font:<file>`                                                                         | Per-user font folder; registered under `HKCU` on Windows, `fc-cache` on Linux                                                                    |
| game-save  | `game_save:<game>` with `chunks` (the save folder packed into one archive)            | Writes each file into the catalog's save folder for this OS and leaves others; waits while the game runs                                         |

More appliers (settings, shortcuts, game saves) plug into the same trait in later phases.
