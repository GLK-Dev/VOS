# VOS — Project Memory for VS Code

A thin client over the `vos` CLI. All logic lives in VOS itself; the extension only
runs `vos ... --json --compact` and renders the result.

## Features

- **Status bar**: registered project, open work session (elapsed time), token ROI
  (tokens saved by context packs) and friction warnings, from `vos ide status <root>`.
  When several registered roots contain the workspace, the nearest one wins.
- **"Why is this here" hover**: hovering the first line of a file (or anywhere, see
  `vos.hover.scope`) shows its area, flags, tags and top related files from `vos why`.
  Results are cached for 60 seconds and invalidated on save.
- **Related files**: `VOS: Why is this file here?` (or a click on the status bar)
  opens a quick pick of related objects and jumps to the chosen file.

## Commands

| Command | Description |
| --- | --- |
| `VOS: Refresh status` | Re-run `vos ide status` and clear the hover cache. |
| `VOS: Why is this file here?` | Quick pick of objects related to the active file. |
| `VOS: Start work session` | `vos session start <project> [--note <goal>]`. |
| `VOS: Stop work session` | `vos session stop <project>`. |
| `VOS: Open Constellation HUD` | Runs `vos ui` in an integrated terminal. |

## Settings

| Setting | Default | Description |
| --- | --- | --- |
| `vos.path` | `vos` | Path to the `vos` executable. |
| `vos.db` | empty | Database path passed as `--db` (empty: `VOS_DB` or `~/.vos/vos.db`). |
| `vos.refreshIntervalSeconds` | `60` | Status polling interval; `0` disables polling, minimum 10. |
| `vos.hover.enabled` | `true` | Show the "why is this here" hover. |
| `vos.hover.scope` | `firstLine` | `firstLine` or `anywhere`. |

## Requirements

A `vos` binary on `PATH` (or configured via `vos.path`) and a project registered
with `vos init` or `vos project create`.

## Development

```sh
npm test                      # pure formatting helpers, node --test
npx @vscode/vsce package      # build vos-vscode-0.1.0.vsix
code --install-extension vos-vscode-0.1.0.vsix
```

## License

See [LICENSE.md](../../LICENSE.md) in the VOS repository.
