# ADR 0011: Developer profile

Status: accepted, 2026-12-02.

## Decision

- **Command-line tools come from the catalog.** A catalog app can list the commands that show it's installed (`commands: [rg]`). Tools found on PATH that map to a catalog app are offered under "Developer tools" and install like any app: winget, Homebrew, Flatpak, or apt through the helper. The catalog adds gh, ripgrep, jq, fzf, Starship, uv, Go, Deno, tmux and kubectl.
- **Language package managers**: packages from `cargo install` and `npm install -g` are offered as `tool:cargo:<crate>` and `tool:npm:<package>`. They install per user, and undo removes one Slipstra installed. Names are checked so nothing can be passed as an option or a path.
- **Home folder paths in dotfiles and app settings** are swapped for `{{home}}` when shared and filled in with each computer's home folder when written (`slipstra_core::template`). Only whole path parts match: `/home/ada` doesn't match inside `/home/adam`. The file carries `"template": true`, so a file that happens to contain `{{home}}` is left alone. On Windows the home folder is written with forward slashes.
- **SSH keys are offered one by one and never by default.** `ssh_key:<name>` carries the private key (read only when picked) and the public key. Like every item it is end-to-end encrypted. "Share everything" skips keys. A key is written readable only by the person (0600, folder 0700). A different key already there under the same name is never replaced.
- **Sync carries on past a failed item.** One item that can't apply (dark mode on a desktop without GNOME's setting, an app that won't install) used to roll back everything synced with it, every time. Sync now uses `keep_going` as Move does: the failed item is put back on its own and tried again next time.

## Known gaps

- Only home folder paths are templated. Other per-computer values in a dotfile stay as they are.
- pip, gem and go install packages aren't covered yet.
