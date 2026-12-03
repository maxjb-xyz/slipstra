# ADR 0012: Generated app catalog

Status: accepted, 2026-12-03.

## Context

The hand-written catalog (`catalog/apps`, about 76 apps) maps each app to its package on winget, Homebrew, Flatpak, apt, snap, pacman and the AUR. Every new app meant a pull request. Most apps people use aren't in it, so Move skipped them.

## Decision

- **A job builds the catalog from the public indexes.** Until launch it runs on Maximus's computer (`pnpm --filter @slipstra/api catalog publish`), because the Workers Free plan's 10 ms of CPU can't read the indexes; the same code runs as the API Worker's cron every six hours once the cron is switched on under Workers Paid. It reads Homebrew's cask and formula lists, winget's index (the `svrooij/winget-pkgs-index` copy, refreshed every four hours) with homepages from each candidate's manifest in `microsoft/winget-pkgs`, Flathub's AppStream, Arch's `core` and `extra` databases and the AUR's package list. Every reader streams, one record at a time, to stay inside a Worker's memory. Code: `apps/api/src/catalog`. Not GitHub Actions: Actions minutes are kept for the one Linux PR check.
- **Matching is by homepage first, name second, with a confidence for every package.** Homepages are compared as the host, the host plus first path part (`google.com/chrome`) and, on code hosts, the repository (`github.com/burntsushi/ripgrep`). A homepage several packages of one index share (`apps.kde.org`, `google.com`) only counts together with the name. A name counts alone only when it's unique in both indexes, and never reaches the install-on-its-own bar. A package that matches two others about equally well matches neither. Packages join greedily, strongest pair first, one per index per app.
- **What the real indexes taught the matcher** (measured on the live indexes on 2026-12-03). winget lists one app many times (Firefox in 100 languages, `ripgrep.MSVC` and `.GNU`, `Chrome.EXE`): each family keeps one package before matching. Release channels never match each other: `firefox@nightly`, `Google.Chrome.Beta`, `JetBrains.GoLand.EAP` and `telegram-desktop-dev-bin` each find their own channel, and names and homepages are counted per channel, so a beta sharing the release's homepage doesn't weaken it. Fonts only match fonts, and language bindings, plugins and `lib*` packages only match each other. A homepage alone counts only when both are the same page. A name and id match whose two homepages disagree needs those homepages to name the same project or owner (`lite-xl.com` and `github.com/lite-xl/lite-xl`), else it isn't published. Arch and the AUR never vouch for each other. A trailing `+` stays in names, so Logitech Options+ isn't Logitech Options.
- **Two bars.** 0.8 and above installs like a hand-written app. 0.5 to 0.8 is published but waits: Move lists it under "Check these matches" with the package and homepage, and it installs only after the person says it's right; the answer is kept on that computer (`catalog/confirmed.json` in the data folder). Below 0.5 isn't published.
- **Only apps that help a Move are published**: a package on at least two of Windows, macOS and Linux, one of them a winget package, a cask or a Flatpak. Libraries that only Homebrew and Arch carry are left out. AUR packages need 10 votes, a maintainer, no out-of-date flag and no VCS build.
- **Hand-written apps always win.** The agent drops a generated app whose id or any package is in `catalog/apps`. `catalog/match-overrides.json` fixes the matcher itself: pairs that are never one app, packages never offered, packages that are one app whatever the matcher thinks.
- **App ids are sticky.** Synced items are `app:<id>`, so a published id must not change. Each run reads the last catalog and keeps the id any of an app's packages had.
- **Fail safe at every step.** A run publishes only if every index downloads, each has at least a set number of packages, the catalog has at least 300 apps and isn't 20% smaller than the last. Otherwise the last catalog stays. The agent downloads `GET /v1/catalog/apps` at start and every six hours, keeps a verified copy, and refuses an older one; offline or with no good copy it uses the built-in catalog.
- **Signed.** The agent installs what the catalog names, so it only trusts a catalog with a good Ed25519 signature from the key built in from `catalog/signing-key.pub`. The Worker signs with the secret `CATALOG_SIGNING_KEY`. Since 2026-12-03 the signature can be **hybrid**: an ML-DSA-65 signature (FIPS 204, post-quantum) alongside the Ed25519 one, made with `@noble/post-quantum` from the secret `CATALOG_SIGNING_KEY_MLDSA` (a 32-byte seed) and checked in the agent with aws-lc-rs. An agent built with a key in `catalog/signing-key-mldsa65.pub` refuses a catalog without both signatures; with `none` there, it checks Ed25519 only. The API serves the second signature in `X-Slipstra-Signature-Mldsa65`, so agents built before keep working. Every package id is checked to be a plain name in the Worker and again in the agent. The elevated helper reads the generated catalog only from the signed copy.
- **Recognising installed apps.** A generated app is found on a Mac by the `.app` its cask installs, on Linux by the Flatpak id of its launcher, and otherwise by name only when no other generated app has that name and the name is at least three letters.

## Setup

Once:

1. `pnpm --filter @slipstra/api catalog keygen` writes the private keys to `~/.slipstra/catalog-signing-key.jwk` and `~/.slipstra/catalog-signing-key-mldsa65.seed` (keep them, never commit them) and the public keys to `catalog/signing-key.pub` and `catalog/signing-key-mldsa65.pub`. It only makes the keys that don't exist yet, so running it again adds the ML-DSA key next to an existing Ed25519 one. Commit the public keys; agents trust the catalog from the first release built with them. Deploy the API before publishing a catalog with both signatures: an older Worker can't read the two-signature envelope.
2. `pnpm --filter @slipstra/api exec wrangler login`, if this computer hasn't deployed the API before.

Each time you want a fresh catalog (weekly is plenty):

```sh
pnpm --filter @slipstra/api catalog publish          # add --first the very first time
```

It downloads the indexes, keeps app ids from the catalog already in R2, signs, checks the signatures against `catalog/signing-key.pub` and `catalog/signing-key-mldsa65.pub`, and uploads `catalog/apps-v1.signed` to the `slipstra-blobs` bucket. If anything fails nothing is uploaded. `catalog generate` does the same into `.catalog/` without uploading, with `review.tsv` listing every match below 0.8.

After launch, on Workers Paid: `wrangler secret put CATALOG_SIGNING_KEY < ~/.slipstra/catalog-signing-key.jwk` and `wrangler secret put CATALOG_SIGNING_KEY_MLDSA < ~/.slipstra/catalog-signing-key-mldsa65.seed`, uncomment `triggers` in `apps/api/wrangler.jsonc` and deploy. The cron then does what `publish` does.

## Known gaps

- winget's index has no homepages, and manifests are fetched 250 per run, so the first full set takes a few runs; until then winget matches lean on names and land in the review band.
- Repology isn't used: its API allows one request a second, too slow for thousands of apps. apt and snap packages come only from the hand-written catalog.
- No live search of the local package managers for apps that aren't in the catalog yet.
