# ADR 0005: Clipboard history

Status: accepted, 2026-12-02. Off until turned on (decided by Maximus).

## Decision

- **Off by default.** The synced item `setting:clipboard-sync` with `{ "enabled": true }` turns it on for every computer on the account; turning it off stops recording everywhere. The history already synced stays until it ages out or is cleared.
- **What's kept**: text (up to 64 KiB) and images (decided by Maximus), as PNG up to 8 MiB and about 33 megapixels. The newest 100 copies from the last 7 days are kept; older ones are deleted on the next copy.
- **Images** don't go through the sync log: the agent encrypts the PNG with the profile key and uploads it to R2 under a keyed hash of its content (`PUT /v1/blobs/clip/<id>`). The history item carries the blob id, size and dimensions. Other computers download it when they deliver it or show it, check it against its id, and cache it until it leaves the history. R2 keys start with the kind (`clip/<account>/<id>`) so a lifecycle rule deletes clipboard blobs after 8 days.
- **Never kept**: copies a password manager marks as private. On macOS, `org.nspasteboard.ConcealedType` or `TransientType` on the pasteboard. On Windows, the `ExcludeClipboardContentFromMonitorProcessing` format, or `CanIncludeInClipboardHistory` set to 0. Linux has no hint the watcher can read yet, so the app offers Delete and Clear.
- **Storage**: each copy is a synced item `clip:<millis>-<random>` (category `clipboard`, everywhere) with `{ kind, text | blob, width, height, bytes, from, fromName, at }`, encrypted like every other item. Deleting writes a tombstone with the content removed.
- **Delivery**: a copy from another computer goes on this clipboard if it's under 2 minutes old and newer than anything copied here, once. Text Slipstra puts on the clipboard isn't recorded again.
- **Watching**: the agent polls every 0.7 s on its own thread. macOS uses the pasteboard's `changeCount`, Windows `GetClipboardSequenceNumber`, Linux (X11 and Wayland, through arboard) compares the text, and checks images every few polls since reading one copies all its pixels. Images are read and written through arboard on every OS.
- Clipboard items and the setting never go through the apply engine, so they don't appear in the Timeline.

## Known gaps

- Tombstones of deleted copies stay in each replica until hub compaction is turned on.
- Files copied in a file manager aren't kept.
- The R2 lifecycle rule for `clip/` (expire after 8 days) is set when the bucket is created; deleting an entry early leaves its encrypted blob until then.
