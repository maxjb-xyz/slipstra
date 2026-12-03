# Releasing Slipstra

## Once: the API

The app needs the API running on Cloudflare before anyone can sign in. From `apps/api`, signed in with `npx wrangler login`:

1. `npx wrangler d1 create slipstra` and put the `database_id` it prints into `wrangler.jsonc`.
2. `npx wrangler r2 bucket create slipstra-blobs`, then the lifecycle rule noted in `wrangler.jsonc`.
3. Sign-in codes are emailed with Resend: verify the sending domain in Resend, set `EMAIL_FROM` in `wrangler.jsonc` to an address on it, and `npx wrangler secret put RESEND_API_KEY`.
4. `npx wrangler d1 migrations apply DB --remote`, then `npx wrangler deploy`. Note the URL it prints (or add a custom domain): that's `SLIPSTRA_API_URL` below.

Run step 4 again whenever `apps/api` changes; migrations only apply once.

## Once: the app

1. Make the updater key pair: `pnpm --filter @slipstra/desktop tauri signer generate -w slipstra-updater.key`. Keep the private key and its password somewhere safe: without them, installed apps can't be updated again.
2. In the repository's GitHub settings:
   - Secrets: `TAURI_SIGNING_PRIVATE_KEY` (the private key file's contents) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, plus `CLOUDFLARE_API_TOKEN` (with R2 write access) and `CLOUDFLARE_ACCOUNT_ID`.
   - Variables: `SLIPSTRA_UPDATER_PUBKEY` (the `.pub` file's contents) and `SLIPSTRA_API_URL` (the deployed API, e.g. `https://api.slipstra.app`).

## Each release

From an up-to-date `main`:

```sh
pnpm release          # next patch, e.g. v0.1.3 -> v0.1.4
pnpm release minor    # v0.1.3 -> v0.2.0
pnpm release 0.1.4    # an exact version; add --dry-run to any of these to preview
```

It tags the latest `main` and pushes the tag. Nothing needs bumping first: the Release workflow takes the version from the tag and writes it into `Cargo.toml`, `Cargo.lock`, `tauri.conf.json` and `apps/desktop/package.json` before building, so the version numbers committed in the repository don't matter. (A plain `git tag v0.1.4 && git push origin v0.1.4` works too.)

To redo a release whose build failed, delete its tag and release it again: `git push origin :refs/tags/v0.1.4 && git tag -d v0.1.4`, then `pnpm release 0.1.4`.

The Release workflow builds and signs the app for macOS (Apple silicon and Intel), Linux (AppImage and deb) and Windows, makes a GitHub release with the installers, and uploads everything to R2 with the manifest last. Installed apps pick it up within six hours.

Installers people download the first time: the `.dmg`, `.AppImage` or `.deb`, and `-setup.exe` from the GitHub release.
