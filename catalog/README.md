# App catalog

One YAML file per app in `apps/`, mapping a single app identity to its package on each OS. This is plain data so mappings can be added through pull requests; `crates/catalog` validates every file in CI.

```yaml
id: vscode # stable id, same as the file name
name: Visual Studio Code
packages:
  winget: Microsoft.VisualStudioCode
  brew_cask: visual-studio-code # GUI apps on macOS; use `brew` for formulae
  flatpak: com.visualstudio.code
```

Supported package keys: `winget`, `brew`, `brew_cask`, `flatpak`, `apt`, `snap`. Apps with no package on an OS are offered as a manual choice during Move.
