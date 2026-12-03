# App catalog

Slipstra knows thousands of apps from the generated catalog, built from the public package indexes with `pnpm --filter @slipstra/api catalog publish` (see `docs/adr/0012-generated-app-catalog.md`). The hand-written apps here always win over generated ones: add one when an app needs alternatives, settings files or commands, or when the generated match is wrong. `match-overrides.json` fixes the matcher itself.

One YAML file per app in `apps/`, mapping a single app identity to its package on each OS. This is plain data so mappings can be added through pull requests; `crates/catalog` validates every file in CI.

```yaml
id: vscode # stable id, same as the file name
name: Visual Studio Code
packages:
  winget: Microsoft.VisualStudioCode
  brew_cask: visual-studio-code # GUI apps on macOS; use `brew` for formulae
  flatpak: com.visualstudio.code
```

Supported package keys: `winget`, `brew`, `brew_cask`, `flatpak`, `apt`, `snap`, `pacman`, `aur`. Optional `bundles` lists the macOS `.app` names that show the app is installed, and `homepage` its website. On Linux, Flatpak is used first; `apt` and `snap` install through the elevated helper, which asks for the person's password. Apps with no package on an OS are offered as a manual choice during Move.

Two optional keys carry an app across systems:

```yaml
id: notepad-plus-plus
name: Notepad++
packages:
  winget: Notepad++.Notepad++
alternatives: # what to install instead where the app has no package
  macos: coteditor # another catalog id that installs on that OS
  linux: gnome-text-editor
```

```yaml
configs: # settings files that mean the same on every OS
  - file: settings.json # unique within the app
    windows: AppData/Roaming/Code/User/settings.json # relative to home, forward slashes
    macos: Library/Application Support/Code/User/settings.json
    linux: # several places: the first whose folder exists is used
      - .config/Code/User/settings.json
      - .var/app/com.visualstudio.code/config/Code/User/settings.json
```

Apps that need the person's account after installing say what to do, for the brief shown after a Move (sign-ins never travel):

```yaml
sign_in: Sign in to Discord # or "Link it from Signal on your phone"
```

## Game saves

`games/` lists games whose saves Slipstra can carry between computers, for saves no cloud keeps:

```yaml
id: stardew-valley
name: Stardew Valley
saves: # the save folder on each OS, relative to home; a list tries each in turn
  windows: AppData/Roaming/StardewValley/Saves
  macos: .config/StardewValley/Saves
  linux: .config/StardewValley/Saves
process: # optional: saves aren't replaced while this is running
  windows: Stardew Valley.exe
  macos: Stardew Valley
  linux: StardewValley
```
