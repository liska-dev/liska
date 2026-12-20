# How tools talk to the Liska core

Tools never open the core's socket themselves. They run the core's CLI, whose
path the core provides to every pane.

## Environment the core sets in every pane

| Variable | Meaning |
|---|---|
| `LISKA_BIN_PATH` | Absolute path of the `liska` executable |
| `LISKA_PANE_ID` | Id of the pane the tool runs in |
| `LISKA_SOCKET_PATH` | The core's API socket (used by the CLI, not by tools) |

If `LISKA_BIN_PATH` or `LISKA_PANE_ID` is missing, the tool is running outside
Liska. It must still work: see "Outside Liska" below.

## Commands a tool runs

All are spawned without a shell, with stdin, stdout and stderr detached, and
must never block the tool's event loop (spawn, then reap in the background).

### Open something in the neighbouring pane

    $LISKA_BIN_PATH open --from-pane $LISKA_PANE_ID [--kind edit|preview|diff] [--line N] [--staged] <path>

- `--kind edit` (default): open the file with the user's editor rule
  (SPEC 6.3). The core decides between an external editor, `liska edit` and
  `liska view`.
- `--kind preview`: render the file in `liska view`.
- `--kind diff`: show the git diff of `<path>`; `--staged` selects the staged
  diff. The core runs `liska-tools diff [--staged] <path>` in the target pane.
- The core owns placement: first open splits to the right of the calling
  pane; later opens reuse the pane this tool pane opened before; a pane with
  unsaved changes is never replaced.

### Report unsaved changes

    $LISKA_BIN_PATH tool-state --pane $LISKA_PANE_ID --dirty true|false

The editor runs this whenever its modified state changes, and once with
`false` on exit. The core uses it to decide whether a pane may be reused.

### Give this pane the whole tab

    $LISKA_BIN_PATH pane zoom --pane $LISKA_PANE_ID --on|--off

The git pane does this around its commit box when it is narrow.

## How the core starts a tool

    liska-tools view  [--readonly-hint] <file>
    liska-tools edit  [--line N] <file>
    liska-tools diff  [--staged] <path>
    liska-tools files [path]
    liska-tools git   [path]

The core reuses a tool pane by ending the tool process and starting a new one
in the same pane, so every tool must exit cleanly and quickly on SIGTERM /
SIGHUP (and console close on Windows), restoring nothing it does not own.

## Theme and keys

The core passes `LISKA_CONFIG_PATH` when it starts a tool. Tools read colours
and key bindings from that file (SPEC 6.2 "One look") and fall back to
built-in defaults when it is absent.

The core does not tell tools about a new theme: an open tool looks four times a
second whether the file has changed, and repaints itself. A file that cannot be
read as TOML changes nothing, as in the core.

While somebody goes through the themes in Liska's settings, nothing is saved
yet. The name of the theme on show is then in the file that
`LISKA_THEME_PREVIEW_PATH` names; the core replaces it in one step and removes
it when a theme is chosen or the settings close. A tool looks at it on every
tick, and shows that theme, with the config's own colours over it, for as long
as the file is there.

## Outside Liska

When the environment variables are missing, "open" falls back to replacing
the current tool in the same terminal: the tool process re-executes itself as
`liska-tools edit|view|diff ...`. Quitting that returns to the shell, not to
the previous tool.
