# ADR 0010: Safe app updates

Status: accepted, 2026-12-02.

## Context

The plan promises one-click updates for the person's apps that are safe: take a snapshot, update, and go back if the app fails to launch.

## Decision

- **Only catalog apps, through their package manager.** The agent asks winget (`winget upgrade`), Homebrew (`brew outdated --json=v2`) or Flatpak (`flatpak remote-ls --updates`) and keeps the packages it can map to catalog apps. apt and snap packages update with the rest of the system.
- **An update is a one-off Timeline entry** (`Engine::run_once` with an `update:<app>` item). It doesn't touch the synced profile or the applied state, but it can be undone like anything else.
- **The snapshot is the old version.** Flatpak notes the exact commit and goes back with `flatpak update --commit`. winget notes the version and reinstalls it with `--version --force`. Homebrew can't install an older version, so its updates are marked as not reversible before they run.
- **"Fails to launch" means it falls over within 8 seconds.** After a Flatpak or Mac app update, the app is started (`flatpak run`, `open -a`). If it exits with an error in that time, the update is put back and the entry is recorded as rolled back. An app still running, or one that hands over and exits cleanly, counts as working, and is left open. winget apps aren't started, because winget doesn't say how.
- **Updates run when the person asks**, from the Updates page or `slipstra updates install`. Nothing updates on its own.

## Known gaps

- A check that the app opens can't catch every broken update.
- winget apps get no launch check.
- Homebrew updates can't be rolled back.
