# Liska tools

`liska-tools` is Liska's second executable. It hosts panels from
[termide](https://github.com/termide/termide) as standalone full-screen
terminal programs, one per pane (SPEC.md sections 2.2 and 6.2). The core
`liska` binary launches it; it can also be run by hand:

```sh
liska-tools view  [--readonly-hint] [--theme <name>] <file>
liska-tools edit  [--line N] [--theme <name>] <file>
liska-tools diff  [--staged] [--theme <name>] <file>
liska-tools files [--theme <name>] [path]
liska-tools git   [--theme <name>] [path]
```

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
    src/files.rs          the file manager tool
    src/files/watch.rs    file watching for the file manager
    src/git.rs            the git status tool
    src/diff.rs           the read-only diff tool
    src/core_link.rs      running the core's CLI (CORE_CONTRACT.md)
    src/theme_config.rs   colours from Liska's config file
    src/host/progress.rs  progress box for background work
    src/host/watch.rs     repository watching for any tool
  scripts/measure.py      start-up and memory benchmark (pty)
  scripts/fixtures/       pages the benchmark opens
  vendor/
    termide/              termide at d5f95e1, depended on in place
    termide.vendor.json   where it came from
    termide.patches.md    every change made to it, and why
    patches/termide/      the same changes as patch files
    crossterm/            crossterm 0.29.0, with one fix to its input reader
    crossterm.vendor.json where it came from
    crossterm.patches.md  the change, and why
    patches/crossterm/    the same change as a patch file
```

## Build and test

Run from `tools/`. The first build fetches crates from crates.io.

```sh
cargo build --release            # target/release/liska-tools
cargo test                       # the host and every tool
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

Measured on Linux, median of 7 runs, with the binary that holds all five
tools (view, edit, diff, git, files). Budgets are from SPEC 2.2. The tables
further down, one per tool, were measured with the same binary in the same
session.

| Case | First complete screen | Idle memory after 2 s |
|---|---|---|
| Markdown, five fenced languages (`fixtures/fences.md`) | 51 ms | 18.4 MB |
| Markdown, termide's README (40 fences: bash, toml) | 22 ms | 14.1 MB |
| Markdown, no code (`fixtures/plain.md`) | 6 ms | 9.7 MB |
| Rust source file (`liska-tools/src/main.rs`) | 31 ms | 11.6 MB |
| Rust source file, 2,000 lines | 44 ms | 15.0 MB |
| Budget | under 150 ms | under 40 MB |

The binary with all five tools is 36.8 MB stripped (36,775,232 bytes; budget
45 MB); with the viewer alone it was 29.0 MB. A clean release build takes
about two minutes on a 64-core machine.

Start-up depends on the language: each one compiles its syntax rules on
first use. Measured per language, all are between 6 and 42 ms except
Haskell at 260 ms, which is over the budget for a `.hs` file or a page with
a `haskell` fence.

## The host

`host::Host` is what termide's application shell is to a panel, for one panel
filling the terminal. It owns the event loop, the frame and title (inside Liska
a title row only: the pane has a frame), the footer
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
termide's theme. An open tool looks four times a second whether the file has
changed, and takes over a new theme by itself:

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

Quit keys are the tool's choice (`Tool::quit_keys`, asked before every
key): the viewer, the diff, the git pane and the file manager quit on `q`,
`Ctrl+C` or `Ctrl+Q`, each keeping `q` and `Ctrl+C` for itself while a
filter or search bar takes typing (and `Ctrl+C` where it copies); the
editor, where every key is text, only on `Ctrl+Q`, which asks about unsaved
changes.

SIGTERM and SIGHUP end every tool the same way (`host/terminal.rs`, through
`Host::stop_flag`): the event loop is left within one 100 ms tick, the
terminal is restored and the process exits with status 0. The tool is not
asked and nothing is saved, because the core ends a tool process to reuse
its pane (`CORE_CONTRACT.md`). Console close on Windows is not handled yet.

Talking to the core is `src/core_link.rs` for every tool: `open` /
`open_with` (kind `edit`, `preview` or `diff`, `--line`, `--staged`), spawned
detached and reaped on a thread; `DirtyReport` for the debounced
`tool-state --dirty`; and, outside Liska, the replacement command line that
`main` runs through `exec_pending` after the terminal is restored
(`liska-tools edit|view|diff ... -- <path>`).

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
- SIGTERM and SIGHUP end the editor, as they end every tool (see "The
  host"), without asking and without saving. Saves are atomic (temporary
  file, then rename), so the file is never left half-written.
- Unsaved state goes to the core as `tool-state --dirty true|false` when it
  has held for 300 ms, and `false` on exit (`core_link::DirtyReport`);
  outside Liska nothing is run.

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

## git

```sh
liska-tools git [path]              # status pane for the repository containing path (default: .)
liska-tools diff [--staged] <file>  # read-only diff of one file
```

`src/git.rs` hosts termide's `GitStatusPanel`; `src/diff.rs` hosts
`GitDiffPanel` in its given-diff mode, which never runs git and cannot stage
or discard. `src/core_link.rs` is the client side of `CORE_CONTRACT.md`, and
`src/host/watch.rs` wraps termide's repository watcher for any tool.

What the git pane does:

- Changed-files tree, staged and unstaged. Started inside a linked worktree
  or a submodule it shows that one, not the main copy around it (termide
  patch 0004). A path in no repository gives a message; any key closes.
- `S` stage, `U` unstage, `Backspace`/`Delete` discard (asks first), `Space`
  file properties, `Ctrl+O` fold, `Ctrl+R` refresh, and the buttons (`Tab`):
  Stage all, Unstage all, Revert all, Commit. Commit opens termide's commit
  dialog: type the message, then `Tab`, `Enter` (or `Ctrl+Enter` where the
  terminal sends it). Commit and discard run on worker threads.
- `Enter` (or `F3`, or a double click) on a file asks the core for its diff
  (`--staged` for a staged row); `E` (or `F4`) asks for the file in the
  editor. Outside Liska the pane replaces itself with `liska-tools diff` or
  `edit`.
- The tree follows the working tree and the index through OS file
  notifications (ignored folders are not watched), refreshing on a worker
  with no git run on the event loop; without a watcher it refreshes every
  2 s. Idle, it runs no git at all.
- Not in version 1 (SPEC 6.2, 11): Push, Pull, Log, the all-files Diff and
  Stash answer "... is not available in Liska". The fetch termide makes on
  opening and on `Ctrl+R` is not made: no remote is contacted, no credential
  asked for, and the ahead/behind counts are those of the last fetch made
  from a shell. A repository without an upstream counts its commits as
  ahead, so the Push button shows there too.
- Discard on an untracked file is refused rather than deleting it; "Revert
  all" does remove untracked files, as its confirmation says.
- Switching branch from the branch list (termide's own, local, hooks off)
  works but is not part of the version 1 scope and has no tests here.

Security (SPEC 7): every git command goes through `termide-git`'s hardened
helper. `liska-tools/tests/hostile_repo.rs` builds a repository whose own
config names a marker-writing program for `core.fsmonitor`, `core.hooksPath`
(eight hooks, also in `.git/hooks`), `diff.external`, a diff driver
`command` and `textconv`, a clean/smudge filter, a merge driver, pager,
editors, `core.sshCommand`, an `ext::` remote, and in two variants
`gpg.program` and `gpg.ssh.defaultKeyCommand` with `commit.gpgSign`. A
control shows plain git runs them; then status, diff (modified, untracked,
deleted, staged), stage, unstage, discard, file properties, the refresh key,
commit and revert-all are driven through both panes and no marker may
exist. The test found one hole, closed by termide patch 0005.

Measured on Linux, release build, 50x200 pty, median of 7 runs, on a
repository with 200 changed files (150 modified, 50 untracked, in 30
folders). "First complete screen" is the frame with the file tree, not the
frame before the first status: `git` waits up to 100 ms for the first status
before it draws, so the first frame is the complete one.

```sh
python3 scripts/measure.py --runs 7 --expect 'file10.rs' -- \
    "$PWD/target/release/liska-tools" git /path/to/repo
```

| Case | First complete screen | Idle memory after 2 s |
|---|---|---|
| `git`, 200 changed files | 43 ms (41 to 48 over two sets of 7) | 9.3 MB |
| `diff` of a modified file (2,000 lines) | 14 ms | 8.7 MB |
| `diff` of an untracked file | 24 ms | 8.0 MB |
| Budget | under 150 ms | under 40 MB |

The very first run after the repository was created took 347 ms (cold file
cache; a status slower than 100 ms opens on the "loading" frame and fills
in at the next 100 ms tick). Over 5 s idle the git pane used no measurable
CPU and started no process (measured before the tools were merged into one
binary; the numbers in the table are the merged binary's).

## files

`liska-tools files [path]` hosts termide's `FileManager` panel on local
folders (SPEC 6.2). `src/files.rs` is what termide's application shell is to
that panel: it answers every `PendingAction` the panel raises.

| Action | In Liska |
|---|---|
| Browse, tree expand, select, search by name and content, file info with live permission switches, go to path (Ctrl+G) | as in termide |
| Enter, F4, double click on a file | `core_link` open, kind `edit`. A program is opened, never run |
| F3 | `core_link` open, kind `preview` |
| Enter on a folder or an archive (zip, tar) | navigates; archives are read-only |
| New file (Ctrl+N), new folder (F7), rename (F2) | done; a taken name is refused or asked about |
| Copy (F5), move (F6) | asks for the destination, pre-filled with the current folder; a trailing `/` means "into" |
| Delete (F8: trash, Shift+F8: for good) | always asks first |
| A name that is taken | termide's conflict dialog: overwrite, skip, rename, and each for all |
| An operation that takes over 0.4 s | progress box; Esc asks whether to cancel. The panel takes no other key until it ends |
| Changes made outside | watched: the repository when inside one, else the folder shown |
| Git status marks | through termide-git's hardened commands (patch 0003) |
| `sftp://`, `ftp://`, `smb://`, `nfs://`, the directory switcher (bookmarks, connections) | "not available in Liska" |
| Pack, unpack, copying out of an archive, replace in files, links instead of copies | "not available in Liska" |
| Open with the system application (O, Alt+Enter) | "not available in Liska": the desktop's handler is chosen by what the file claims to be, and runs some kinds |

Copy, move, delete and trash run on termide's `file-ops` workers; the tool
polls them on the host tick. Outside Liska (no `LISKA_BIN_PATH`), opening a
file ends the file manager and replaces it with `liska-tools edit|view`.

Two optional `host::Tool` hooks were added for it: `render_overlay` (drawn
over the panel, under dialogs: the progress box) and `on_modal_poll` (called
while a tool's own dialog is open, after each event and on each tick).

Measured as above (release build, 50x200 pty, fresh `HOME`, median of 7) in
a folder with 2,000 entries:

| Case | First complete screen | Idle memory after 2 s |
|---|---|---|
| 2,000 files | 17 ms | 9.2 MB |
| 1,900 files and 100 folders | 17 ms | 9.3 MB |
| Git repository of 2,000 files, one modified (marks on the first screen) | 21 ms | 9.6 MB |
| Budget | under 150 ms | under 40 MB |

Folder sizes in the wide view are filled in after the first
screen, in the background. The tool waits up to 90 ms from its start for git
to answer, so that the marks are on the first screen; a slower repository
gets them at a later tick.

## edit

Measured on Linux with the method above (release build, 50x200 pty,
fresh empty `HOME`, median of 7 runs). The editor takes typed text, so the
benchmark quits it with Ctrl+Q:

```sh
python3 scripts/measure.py --runs 7 --quit '\x11' --expect Rust -- \
    "$PWD/target/release/liska-tools" edit /path/to/big.rs
```

| Case | First complete screen | Idle memory after 2 s |
|---|---|---|
| Rust source, 2,000 lines | 37 ms | 14.2 MB |
| Rust source, 2,000 lines, `--line 1900` | 40 ms | 12.2 MB |
| The same file in a git repository, one line changed | 133 ms | 15.5 MB |
| Plain text, 2,000 lines (`.txt`) | 8 ms | 10.6 MB |
| Budget | under 150 ms | under 40 MB |

In a repository the text is on screen, highlighted, after 28 ms; the change
markers are read from git on a worker thread and are drawn at the host's
next 100 ms tick, which is what the 133 ms measures. One thread and no child
process at idle; nothing is written under `HOME`.
