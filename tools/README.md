# Liska tools

`liska-tools` is Liska's second executable. It hosts panels from
[termide](https://github.com/termide/termide) as standalone full-screen
terminal programs, one per pane (SPEC.md sections 2.2 and 6.2). The core
`liska` binary launches it; it can also be run by hand:

```sh
liska-tools view [--readonly-hint] [--theme <name>] <file>
liska-tools edit [--line N] [--theme <name>] <file>
```

`files [path]` and `git [path]` are reserved: they print
"not implemented yet" and exit with status 2.

## Layout

```
tools/
  Cargo.toml              this workspace, separate from the core's
  rust-toolchain.toml     1.100.1, the toolchain termide pins
  liska-tools/
    src/main.rs           command line
    src/host/             the shared tool host
      mod.rs              Tool trait, Host (render, input, tick, dialogs)
      dialogs.rs          panel prompts -> termide-modal widgets -> PanelCommand
      terminal.rs         raw mode, event loop, restore on exit and panic
    src/view.rs           the viewer tool
    src/edit.rs           the editor tool
    src/core_link.rs      running the core's CLI (CORE_CONTRACT.md)
    src/theme_config.rs   colours from Liska's config file
  scripts/measure.py      start-up and memory benchmark (pty)
  scripts/fixtures/       pages the benchmark opens
  vendor/
    termide/              termide at d5f95e1, depended on in place
    termide.vendor.json   where it came from
    termide.patches.md    every change made to it, and why
    patches/termide/      the same changes as patch files
```

## Build and test

Run from `tools/`. The first build fetches crates from crates.io.

```sh
cargo build --release            # target/release/liska-tools
cargo test                       # the host and the viewer
cargo clippy --all-targets

# termide's own tests for the crates Liska patches or relies on
cd vendor/termide
cargo test -p termide-highlight -p termide-git -p termide-vfs \
           -p termide-viewer -p termide-panel-markdown -p termide-panel-editor
```

Build and test only the crates under `vendor/termide/crates`. termide's root
package is kept so its workspace resolves, but it is not built: it needs
files that are not vendored.

Benchmark (release build, 50x200 pty, fresh empty `HOME`):

```sh
python3 scripts/measure.py --expect 'End of fences' -- \
    "$PWD/target/release/liska-tools" view "$PWD/scripts/fixtures/fences.md"
```

Measured at M4 on Linux, median of 7 runs. Budgets are from SPEC 2.2.

| Case | First complete screen | Idle memory after 2 s |
|---|---|---|
| Markdown, five fenced languages (`fixtures/fences.md`) | 50 ms | 17.0 MB |
| Markdown, termide's README (40 fences: bash, toml) | 23 ms | 14.4 MB |
| Markdown, no code (`fixtures/plain.md`) | 7 ms | 8.4 MB |
| Rust source file | 32 ms | 11.6 MB |
| Budget | under 150 ms | under 40 MB |

The binary is 29.0 MB stripped (32.3 MB unstripped; budget 45 MB), from 273
crates; a clean release build takes about 90 s on a 64-core machine.

Start-up depends on the language: each one compiles its syntax rules on
first use. Measured per language, all are between 6 and 42 ms except
Haskell at 260 ms, which is over the budget for a `.hs` file or a page with
a `haskell` fence.

## The host

`host::Host` is what termide's application shell is to a panel, for one panel
filling the terminal. It owns the event loop, the frame and title, the footer
(a hint or a status message on the left, a position on the right), key,
mouse, wheel and paste input, a 100 ms tick, and the dialogs. It renders into
a ratatui `Buffer` and takes crossterm events, so tests drive it without a
terminal (`src/host/tests.rs`).

Config is termide's defaults with `Config::normalize()` applied. termide's
own config file is never read. The interface language is always English.

Colours come from Liska's config file, named by `LISKA_CONFIG_PATH`
(`src/theme_config.rs`): `[theme] name` (and `auto_switch`, `dark_name`,
`light_name`), `[theme.custom]` with its `dark` and `light` tables, and the
older `[ui] accent`, resolved as the core resolves them and mapped onto
termide's theme:

| termide `Theme` | Liska palette |
|---|---|
| `bg` | `panel_bg` |
| `fg`, `selected_fg` | `text` |
| `accented_bg` (cursor line, bars) | `surface0` |
| `accented_fg` (border, title, marks) | `accent` |
| `selected_bg` | `selection_bg` (`surface1` when that is unset) |
| `disabled` | `overlay0` |
| `success`, `warning`, `error` | `green`, `yellow`, `red` |

The eighteen built-in palettes are copied from the core's
`src/app/state.rs`; keep the table in `theme_config.rs` in step with it.
Without the variable or the file, termide's default theme is used. A file
that is not TOML also gives the default theme, with one warning on the
footer; an unknown theme name falls back as in the core, with a warning; a
colour that cannot be read keeps the theme's. `--theme <name>` or
`LISKA_THEME` names a termide theme outright and wins over the file. With
`auto_switch` a tool cannot ask the terminal whether it is light: it takes
`LISKA_APPEARANCE=light|dark` if the core sets it, and dark otherwise.

Key bindings are not read from the file. Liska's `[keys]` are the
multiplexer's own and name nothing a tool does, and the core warns about
config keys it does not know, so a tools table would need the core's
schema to change first. Tools keep termide's default keys.

What the host does with a panel's `PanelEvent`s:

| Event | Host |
|---|---|
| `NeedsRedraw` | redraws |
| `ClosePanel` | quits |
| `ShowMessage`, `SetStatusMessage` (not an error) | footer, for 4 s |
| `ShowError`, `SetStatusMessage` (error) | error box |
| `ShowConfirm` with `ConfirmAction::Custom` | confirm box; yes -> `PanelCommand::Confirmed` |
| `ShowInput` with `InputAction::Custom` | one-line input; -> `PanelCommand::InputSubmitted` |
| `ShowSelect`, `ShowChoice` | list or buttons; -> `PanelCommand::SelectionMade` |
| `CopyToClipboard` | system clipboard, or OSC 52 without a display |
| anything else | `Tool::on_event` |

Dialogs are termide-modal's own widgets. Any `ActiveModal` can be shown; a
tool opens the ones the host does not route itself (see below).

## The editor

`liska-tools edit` hosts termide's `Editor` panel; `src/edit.rs` is what
termide's application shell is to it.

- A path that does not exist opens an empty buffer titled `name [new]`; the
  first save creates the file (and its folder).
- Keys are termide's defaults: `Ctrl+S` / `F2` save, `Ctrl+Shift+S` save as,
  `Ctrl+F` find, `Ctrl+H` replace, `F3` / `Shift+F3` next and previous match,
  `Ctrl+Z` / `Ctrl+Y` undo and redo, `Ctrl+C` / `Ctrl+X` / `Ctrl+V`
  clipboard, `Ctrl+Shift+R` reload, `Ctrl+E` read-only. Added by the tool:
  `Ctrl+G` go to line (`line` or `line:column`) and `Ctrl+Q` quit. Only
  `Ctrl+Q` quits; with unsaved changes it asks Save / Discard / Cancel.
- The file is looked at every 500 ms. An unmodified buffer reloads silently;
  a modified one asks Reload / Keep mine, and after "Keep mine" the next save
  overwrites the file.
- Git change markers and blame come from termide-git's hardened commands on
  worker threads; the repository's index and HEAD are watched so the markers
  follow a commit made elsewhere.
- No language server, debug adapter or outline: no `LspManager` is created.
  Keys and clicks that would ask for one (go to definition, references,
  hover, completion, rename, code actions, breakpoints, start debugging)
  show "... not available in Liska" on the footer and change nothing.
  Folding works, by indentation.
- SIGTERM and SIGHUP end the editor without asking and without saving.
  Saves are atomic (temporary file, then rename), so the file is never left
  half-written.
- Unsaved state goes to the core as `tool-state --dirty true|false` when it
  has held for 300 ms, and `false` on exit; outside Liska nothing is run.

## Adding a panel

1. Add the termide crate to `[workspace.dependencies]` in `Cargo.toml` and
   to `liska-tools/Cargo.toml`.
2. Write a module with a struct that owns the panel and implements
   `host::Tool`. Only `panel()` and `panel_ref()` are required:

   ```rust
   pub struct GitTool { panel: GitStatusPanel }

   impl Tool for GitTool {
       fn panel(&mut self) -> &mut dyn Panel { &mut self.panel }
       fn panel_ref(&self) -> &dyn Panel { &self.panel }
   }
   ```

3. Override what the panel needs:
   - `on_event`: the events only this tool understands (open a file, open a
     diff). Use `HostCtx` to quit, redraw, show a status or error, raise
     another event, or open a dialog.
   - `take_modal` / `on_modal_result`: termide panels with a
     `take_modal_request()` return a `(PendingAction, ActiveModal)`. Return
     the modal with the pending action boxed as the token; the host shows
     it and hands token and answer back, and the tool does what termide's
     `app/src/app/modal_handler.rs` does for that action.
   - `on_tick`: polling, such as file or repository watching.
   - `handle_key`: keys of the tool's own, before the panel sees them.
   - `quit_keys`: a tool that takes typed text gives up `q` (and `Ctrl+C`);
     `QuitKeys::CTRL_Q` is ready for that.
   - `title`, `footer`, `footer_right`, `wheel_lines`.
4. Add the subcommand in `main.rs` and call `host::run(tool, &options)`.
5. Add tests next to the module that open real files or repositories in a
   temporary directory and check rendered frames (`src/view/tests.rs`).

Rules that apply to every tool (SPEC 7): opening or browsing a folder must
never run code from it, and tools make no network connections. Run `git`
only through termide-git, whose commands are hardened by patch 0003; do not
build `git` commands by hand.

## Changing vendored termide

Keep changes small. For each one: edit under `vendor/termide/`, run that
crate's tests, save `git diff HEAD -- tools/vendor/termide` as the next
numbered file in `vendor/patches/termide/`, add a row to
`vendor/termide.patches.md`, and commit the three together. To move to a
newer termide, replace the tree, commit it unmodified, then re-apply the
patches in order.

## edit

Measured at M8 on Linux with the method above (release build, 50x200 pty,
fresh empty `HOME`, median of 7 runs). The editor takes typed text, so the
benchmark quits it with Ctrl+Q:

```sh
python3 scripts/measure.py --runs 7 --quit '\x11' --expect Rust -- \
    "$PWD/target/release/liska-tools" edit /path/to/big.rs
```

| Case | First complete screen | Idle memory after 2 s |
|---|---|---|
| Rust source, 2,000 lines | 44 ms | 15.0 MB |
| Rust source, 2,000 lines, `--line 1900` | 46 ms | 15.0 MB |
| The same file in a git repository, one line changed | 130 ms | 16.5 MB |
| Plain text, 2,000 lines (`.txt`) | 9 ms | 9.9 MB |
| Budget | under 150 ms | under 40 MB |

In a repository the text is on screen, highlighted, after 28 ms; the change
markers are read from git on a worker thread and are drawn at the host's
next 100 ms tick, which is what the 130 ms measures. One thread and no child
process at idle; nothing is written under `HOME`.

With the editor the binary is 30.9 MB stripped (budget 45 MB).
