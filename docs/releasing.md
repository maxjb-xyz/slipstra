# Releasing Slipstra

## Once

1. Make the updater key pair: `pnpm --filter @slipstra/desktop tauri signer generate -w slipstra-updater.key`. Keep the private key and its password somewhere safe: without them, installed apps can't be updated again.
2. In the repository's GitHub settings:
   - Secrets: `TAURI_SIGNING_PRIVATE_KEY` (the private key file's contents) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, plus `CLOUDFLARE_API_TOKEN` (with R2 write access) and `CLOUDFLARE_ACCOUNT_ID`.
   - Variables: `SLIPSTRA_UPDATER_PUBKEY` (the `.pub` file's contents) and `SLIPSTRA_API_URL` (the deployed API, e.g. `https://api.slipstra.app`).

## Each release

1. Set the same version in `Cargo.toml` (`[workspace.package]`), `apps/desktop/src-tauri/tauri.conf.json` and `apps/desktop/package.json`, and merge it.
2. Tag it: `git tag v0.1.0 && git push origin v0.1.0`.

The Release workflow builds and signs the app for macOS (Apple silicon and Intel), Linux (AppImage and deb) and Windows, makes a GitHub release with the installers, and uploads everything to R2 with the manifest last. Installed apps pick it up within six hours.

Installers people download the first time: the `.dmg`, `.AppImage` or `.deb`, and `-setup.exe` from the GitHub release.
