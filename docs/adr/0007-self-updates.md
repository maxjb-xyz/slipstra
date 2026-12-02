# ADR 0007: Keeping Slipstra up to date

Status: accepted, 2026-12-02.

## The app

The desktop app uses the Tauri updater. It reads `GET /v1/updates/latest.json` on the Slipstra API 30 seconds after it starts and every six hours after that.

- The API serves the manifest from R2 (`releases/latest.json`), with each file name turned into a link under `/v1/updates/files/`. The repository is private, so GitHub release downloads wouldn't work for the app; R2 also keeps updates working before anyone signs in.
- Every build is signed with the updater key, and the app only installs a build whose signature checks out with the public key built into it. `requireSignedVersion` is on: the signature also has to name the version the manifest announces, so nobody who can change the manifest can roll people back to an older signed build. The API is trusted for nothing.
- An update is downloaded and verified in the background. If the window is closed (only the tray is open), it's installed and the app restarts at once. Otherwise Settings and the tray offer "Restart to update".
- A build without the public key (any local build) never checks.

## The agent

The agent ships inside the app (Tauri `externalBin`) but never runs from there. When the app starts and the running agent is missing or a different version, it runs the bundled `slipstra-agent deploy`, which:

1. asks the running agent to drain: it stops taking changes, waits for an apply or undo in progress, saves sync state and stops syncing;
2. stops the login service (launchd unload, `systemctl --user stop`, `schtasks /End`), so launchd's KeepAlive doesn't bring the old one back;
3. copies itself to `<data dir>/bin/slipstra-agent` through a temporary file and a rename;
4. points the login service at that copy and starts it, then waits until the new version answers.

Running from the data folder means an update can replace the app (or an AppImage that mounts somewhere new each run) while the old agent is running, and Windows never has to overwrite an exe that's in use.

## Releasing

See [releasing.md](../releasing.md). Builds are unsigned on Windows and ad-hoc signed on macOS for now, as planned; Apple notarization comes before a public release.
