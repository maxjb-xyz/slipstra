# ADR 0009: The elevated helper

Status: accepted, 2026-12-02.

## Context

The agent runs as the person, with no admin rights. winget, Homebrew and per-user Flatpak cover most apps without them. On Linux, though, many people have no Flatpak, and some apps only come as apt or snap packages, which need root.

## Decision

- **The helper is a subcommand of the agent binary**: `slipstra-agent helper <install|remove> <apt|snap> <catalog app id>`. That keeps one binary to ship, deploy and update (ADR 0007).
- **It takes a catalog app id, never a package name or a command.** The package comes from the catalog built into the binary, and is checked again as a plain package name, so the helper can only install or remove what the catalog lists. It refuses to run unless it is root.
- **The agent asks the OS to elevate it**: `pkexec` on Linux, which shows the system's own password prompt naming the command. Nothing is cached: every system install asks.
- **Flatpak comes first.** It needs no password, so apt and snap are used only when Flatpak isn't installed or the app has no Flatpak. The plan says "install Git with apt (asks for your password)".
- **Undo** removes a system package Slipstra installed, through the helper as well.

## Known gaps

- The helper runs from the agent's folder in the person's data directory. Anyone who can write there could already run code as the person, but the password prompt would then elevate their code. A root-owned install location (a .deb or .rpm package) closes this, and comes with Linux packaging.
- Windows and macOS don't use the helper yet: winget and Homebrew install per user. Machine-wide installs and system settings that need admin come later.
- A Move with several system packages asks for the password once per package.
