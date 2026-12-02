# ADR 0006: Synced files and dotfiles

Status: accepted, 2026-12-02.

## Context

File items carried their content inline in the sync log. The hub refuses an op over 256 KiB of ciphertext, and a WebSocket message tops out at 1 MiB, so a dotfile over about 190 KB couldn't sync. Worse, the refused op stayed at the head of the push queue and blocked every later edit.

## Decision

- **Inline up to 64 KiB of text.** Anything bigger, or binary, is split into 4 MiB chunks. Each chunk is encrypted with the profile key and stored in R2 as a blob of kind `file`, named by a keyed hash of its content (the same scheme as clipboard images, ADR 0005). The item keeps `{ path, chunks: [ids], bytes }`.
- **The agent moves content out on edit.** Any edit that carries `content` over 64 KiB, or `contentBase64`, is uploaded first. The chunks are also kept locally.
- **Other computers download before they apply.** Before each apply, the agent downloads missing chunks for this computer's effective items into `blobs/file/` in its data folder. The file applier reads them from there, checks the total size, and skips the step ("waiting to download this file") until they're all present. Chunks no live item uses are deleted.
- **Size limit stays 8 MiB.** That's the limit for keeping a snapshot in the Timeline (ADR 0003). Bigger files, game saves for example, need snapshots outside the Timeline JSON first.
- **Stopping a file's sync leaves the file.** This matches apps, look and extensions. Undo still removes a file Slipstra wrote.
- **Dotfiles in "What to sync"**: files from the dev scan, up to 1 MiB. Shell startup files (`.bashrc`, `.bash_profile`, `.zshrc`, `.zprofile`, `.profile`) sync to the same OS; the rest sync everywhere. `.npmrc` usually holds a token, so it isn't offered. Folders (`.config/nvim`) aren't offered yet.
- **The push queue can't be blocked.** The sync client seals each pending edit, drops any over the hub's 256 KiB op limit with a warning, and caps a push at 768 KiB. Deletions carry no content.

## Known gaps

- Local edits to a synced file aren't picked up on their own yet. Sharing the file again sends the new content.
- R2 chunks no item uses anymore aren't deleted on the server yet.
