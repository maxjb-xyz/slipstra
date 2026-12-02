# ADR 0012: Public setup pages and Discover

Status: accepted, 2026-12-02.

## Decision

- **A setup page is a separate, unencrypted copy.** Publishing never opens the synced profile to the server. The agent builds a public copy of the items this computer uses, the person unticks what they don't want, and the API stores that copy in D1 (`setups`). Taking a page down deletes it.
- **Only items that say nothing personal can be published**: catalog apps (`app:<id>`, no value), Chrome extensions (id and name), light or dark mode, named OS settings (on or off), Steam games (app id and name) and cargo or npm tools (manager and package name). Files, dotfiles, app settings, bookmarks, fonts, game saves, SSH keys and Wi-Fi never qualify. The agent filters to this list, and the API checks every item again against a strict schema and refuses anything else, whatever the client sends.
- **Trying a setup checks everything again on the way in.** The page is someone else's data. The agent re-validates each item against the same list (id, category and every field), drops the rest, and shows a dry run of only what would change here. Nothing changes until the person goes ahead.
- **A tried setup comes to this computer only.** Items are added device-scoped, so they don't spread to the person's other computers. When signed in they join the synced profile for this computer (so sync doesn't take them away again); when not signed in they're applied directly. Either way each step is in the Timeline and can be undone.
- **Links**: a page lives at `/s/<id>` with a 12-character random id, served with a CSP that allows no scripts. `slipstra setup try <id or link>` and the desktop Discover page take either form. Discover lists the newest pages and searches titles. An account can have up to 20 pages, and only an approved computer can publish.

## Known gaps

- No deep link yet: "Apply" on the web page tells people to paste the link into Slipstra rather than opening the app.
- No moderation, reporting or ranking in Discover beyond newest first.
- A page is a snapshot; it doesn't follow later changes to the person's setup. Publish again to update.
