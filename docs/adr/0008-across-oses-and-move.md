# ADR 0008: Apps, settings, game saves and Move across operating systems

Status: accepted, 2026-12-02.

## Context

Phase 3 makes a setup follow someone from Windows to a Mac or Linux. Until now apps synced only to computers on the same OS, and nothing carried OS settings, app settings files or game saves.

## Decision

- **Apps sync everywhere.** `app:<id>` is shared to every computer unless no other OS can have the app. Where the app has no package, the catalog's `alternatives.<os>` names another catalog app to install instead (CotEditor on a Mac for Notepad++). The plan says "install CotEditor instead of Notepad++".
- **App settings files** are listed per app in the catalog (`configs`) with each OS's path. `app_config:<app>:<file>` carries the content like any synced file (ADR 0006); the applier writes it where this OS keeps it. When the catalog lists several places, as for an app that may be a Flatpak, the first whose folder exists wins.
- **OS settings** come from one table in `slipstra_scan::settings`, used by both the scan and the applier: show file extensions, show hidden files, natural scrolling and the 24-hour clock, through the registry, `defaults` and gsettings. A setting with no match on an OS is skipped there with that reason. Undo writes back each value, or clears it if it wasn't set. Keyboard shortcuts are left for later: they don't map one to one.
- **Game saves** are listed in `catalog/games`. A save folder is packed into one archive (sorted paths, so the same folder always packs the same) and travels as file chunks, up to 8 MiB. Applying writes each file and leaves other files alone, so a save slot only one computer has survives. It waits while the game is running.
- **Saves are sent again as they change.** Every minute the agent packs each synced save folder and compares its hash with the synced one. Only a computer that has applied the item before sends a change. If another computer's newer save is still waiting here (the game was open), the one made here wins as the newest, and the other is kept as a conflict record (`slipstra_core::conflict`), so nothing is lost and the person can pick.

## Known gaps

- Saves over 8 MiB (big Minecraft worlds) aren't offered yet.
- Saves inside a game's install folder, and Proton prefixes on Linux, aren't covered.
- Some settings only take effect after Finder or Explorer restarts, or after signing out.

## Move

- **A new computer waits for review.** When a computer with nothing applied first receives the synced profile from sync, it doesn't apply it. `move.json` in the data folder says `review`. A computer that already has things applied, or whose first change came from the person on it, is `done` and syncs as before.
- **The review is the dry run.** The app's Move page (and `slipstra move`) lists every step with what can't happen here and why. Files download first so the list is accurate. The person unticks what they don't want here (a device-level skip, as in "not on this computer"), and can pick a catalog app for an app with no match on this system; that app is added for this computer only.
- **Starting applies with progress and carries on past failures.** `Engine::apply_with` with `keep_going` puts back a failed step on its own and records it as failed, so one app that won't install doesn't undo the rest. Failed steps stay out of the applied state, so the next sync tries them again. The whole Move is one Timeline entry, so one undo takes it back.
