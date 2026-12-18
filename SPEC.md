# Liska specification

Status: draft 4, 2026-12-18. Agreed in a design interview. Nothing of Liska is
built yet. herdr has been built and measured on Linux and Windows as the
baseline, and two termide panels have been run in a trial host.

## 1. Summary

Liska is a light terminal multiplexer in which every window is a terminal
pane. A pane can run a shell, an agent harness, or one of Liska's built-in
tools: file manager, git status, file editor, markdown viewer. The aim is the
working feel of VS Code (files, git, editor and terminals side by side,
arranged with the mouse) in a terminal program that starts fast and stays
small.

Liska is a hard fork of [herdr](https://github.com/ogulcancelik/herdr). The
built-in tools are ported from [termide](https://github.com/termide/termide).
Ideas, but no code, come from [zellij](https://github.com/zellij-org/zellij).

## 2. Goals and limits

- Every window is a terminal pane. The multiplexer core draws no tool UI.
- Windows-native first. Linux and macOS keep building and passing tests.
- Two executables: the core `liska`, and `liska-tools` holding all the tool
  panes. Users only ever type `liska`.
- Built for the author's daily use first; open source from the start.
- No network access unless the user starts something that needs it.

### 2.1 Core limits

Limits apply to the core multiplexer alone and are set per platform.

Baseline: unmodified herdr v0.9.5, release build, 2026-12-18. Linux is WSL2;
Windows is a native build with Visual Studio 2019.

| Measure | Linux measured | Linux limit | Windows measured | Windows limit |
|---|---|---|---|---|
| Binary size (unstripped) | 32.2 MB | 35.4 MB | 27.6 MB | 30.4 MB |
| Idle memory, ten panes, one client | 50 MB | 55 MB | 39 MB (see note) | 43 MB, provisional |
| Cold start, server not running | 1.9 to 2.1 s | 500 ms | about 0.5 s | 500 ms |
| Reattach, screen complete | about 265 ms | target under 100 ms; must not exceed 290 ms | not measured | same as Linux until measured |

- Binary size and memory limits are the measured value plus 10%.
- Memory counts the Liska processes only, not the programs running in panes.
- **Windows memory note:** the client was started minimised, and Windows
  shrinks the memory of minimised windows, so 39 MB is probably low. It is
  re-measured with a visible window in M1.
- **Windows cold start** was timed until the server answered an API call,
  not until first screen output, so it is not directly comparable to Linux.
- **Windows reattach** needs a console test harness, built in M1.

Why the start times are what they are, and what M1 changes:

- **Cold start.** At startup herdr's server searches every folder on `PATH`
  for 13 agent programs before it opens its socket. On the WSL test machine
  `PATH` has 98 entries, 74 of them on `/mnt/c`, where each lookup is slow;
  that search took about two seconds. With those entries removed the same
  binary gave first output in 113 to 198 ms. M1 moves the search to the
  background, after the server is up. The 500 ms limit is firm on both
  platforms.
- **Reattach.** The server checks for new clients only every 250 ms. M1
  makes it accept clients immediately. herdr chose that interval to avoid
  idle CPU use, so the fix must not bring idle CPU use back. "Under 100 ms"
  is an estimate, which is why 290 ms stays as the line that must hold.

### 2.2 Tool limits

Each tool pane is a separate process with its own budget.

| Measure | Limit | Trial host, measured on Linux |
|---|---|---|
| Startup to first full screen | under 150 ms per tool | about 505 ms (7 ms without syntax highlighting) |
| Idle memory | under 40 MB per tool | 37 MB, peak 40.4 MB |
| `liska-tools` binary size | under 45 MB | 30 to 34 MB for a single tool |

- **Startup misses the budget today.** termide compiles the syntax rules
  for every language at once on first use. The editor always pays this; the
  viewer pays it for any document with a code block. Liska patches this
  (section 6.2) and keeps the 150 ms budget. Whether the patch reaches
  150 ms is unproven until it exists.
- **Memory is close to the limit but mostly shared.** About 27 MB of the
  37 MB is the grammar tables, which all open tool panes share, so several
  tool panes cost far less than 37 MB each. The limit is revisited only if
  the git pane or file manager exceeds it.
- **Binary size is mostly grammars.** About 22 MB is the syntax grammars for
  roughly 25 languages. All are kept; `liska-tools` gets its own limit
  instead of a trimmed language set.

### 2.3 Enforcement

- Binary sizes are checked in CI and fail the build when over the limit.
- Startup and memory are reported by a benchmark and checked by hand at each
  milestone. They are too noisy on shared CI machines to fail a build.

## 3. Base and licensing

- **Base:** herdr at commit `fc0f99a` (v0.9.5), Apache-2.0.
- **Fork type:** hard fork. Liska is renamed and restructured freely. Upstream
  fixes are cherry-picked by hand when wanted; mergeability is not a goal.
- **License:** Apache-2.0.
- **Attribution:** herdr's and termide's copyright notices are kept. A
  `NOTICE` file credits both. termide is MIT (commit `d5f95e1`, v0.52.2).
- **Terminal engine:** herdr's vendored libghostty-vt is kept. Building needs
  Zig 0.16.0 and, on Windows, Visual Studio Build Tools.
- **Engine provenance:** the vendored tree was compared file by file with
  official Ghostty at commit `44f2a44df`. Of 1,339 files, 1,324 are
  identical, 14 match exactly after applying herdr's six documented patches,
  and one is a generated `VERSION` file. The patches themselves have been
  reviewed (section 7).

## 4. Kept from herdr

Unchanged in version 1:

- Workspaces and tabs
- Background server, detach and reattach
- Session restore after restart
- Copy mode and mouse text selection
- Right-click menus, click to focus, drag split borders to resize
- Socket API and its CLI
- Agent detection and all existing agent integrations
- Agent status sidebar (blocked, working, idle, done); it must be hideable
- tmux-style prefix key bindings (`ctrl+b` by default)

## 5. Removed from herdr

- Self-update (`herdr update`) and its Windows PowerShell path
- Background version check and agent-detection manifest fetch
- Remote mode (`--remote`), including uploading a binary to other hosts
- Plugin system (`plugin install`, `plugin.link`)

These removals also close the audit findings on unsigned updates, optional
checksums and third-party code execution.

## 6. New features

### 6.1 Shell profiles

- A profile is a named entry in the config file: name, command, arguments,
  starting folder, environment variables.
- **Detection on Windows:** PowerShell 7, Windows PowerShell, cmd, Git Bash,
  and one profile per installed WSL distro. A WSL profile is named after the
  distro, for example "Ubuntu (WSL)", and starts in that distro's home
  folder. Docker's internal distros (`docker-desktop` and similar) are
  skipped.
- **Detection on Linux and macOS:** the login shell first, then the other
  entries of `/etc/shells` after removing duplicates (the same program under
  `/bin` and `/usr/bin`), non-interactive entries such as `nologin` and
  `false`, and plain `sh`.
- **When detection runs:** once, on first start, and the result is written
  into the config file. The config file is the single source of truth.
  `liska profiles detect` runs detection again; it only adds profiles that
  are missing, matched by command path, and never changes or removes
  existing ones.
- **Missing program:** a profile whose program no longer exists stays in the
  picker, greyed out with a "not found" note.
- **Picker and default:** the "new pane" and "new tab" actions offer a
  profile picker. `default_profile` chooses what opens without the picker.
  It defaults to PowerShell 7 if installed, otherwise Windows PowerShell, on
  Windows, and to the login shell on Linux and macOS.
- Existing panes keep their profile until recreated.

### 6.2 Tool panes

Each tool runs as an ordinary program in an ordinary pane. All four live in
one second executable, `liska-tools`; the `liska` subcommands below launch
it, so the core binary stays small.

| Command | Tool |
|---|---|
| `liska files [path]` | File manager |
| `liska git [path]` | Git status |
| `liska edit <file>` | File editor |
| `liska view <file>` | Markdown and file viewer |

How the tools are built:

- **Vendored termide with a patch list:** termide's crates are included
  whole at a pinned commit (`d5f95e1`) and depended on in place, not copied
  and trimmed. Each panel pulls in roughly 130,000 to 157,000 lines of
  termide's internal crates, so trimming would mean refactoring termide
  before anything works. Changes to termide are kept as a short documented
  patch list, which starts with two patches:
  1. **Load syntax rules one language at a time,** only when a file of that
     language is opened, instead of all languages on first use. This is what
     the 150 ms startup budget depends on.
  2. **Switch off the remote file backends** (SFTP, FTP, SMB, NFS) by
     changing the default features of termide's file crate, keeping archive
     support. This cannot be done from outside termide. It changes size and
     speed very little, but removes about 120 dependencies, including the
     SSH and TLS libraries, from what Liska ships.
- **One shared tool host:** a single host program provides what termide's
  app shell provides to a panel: the event loop, per-frame render into a
  full-terminal buffer, key and mouse input, the dialogs panels request
  (confirm, text input, commit message, selection lists), the theme, and
  file-change notifications. It is written in M4 and extended as each tool
  arrives.
- **Language:** English only. termide's text layer already falls back to
  built-in English, so nothing is removed; no other languages are shipped.

What the trial host established (markdown viewer and editor, Linux):

- Both compiled against unmodified termide on the first attempt and ran in
  a host of about 150 lines. Scrolling, typing and saving work.
- The host must call `config.normalize()` after creating the default
  config; without it key bindings are empty and save does not work.
- The host draws the pane frame and title itself.
- No logger, async runtime or text-layer setup is needed.
- The editor saves local files by itself. Save As, and anything involving a
  dialog, needs the host's dialog support.
- No LSP process is started unless the host attaches one.
- Not yet tried in the host: the git pane, the file manager, dialogs, the
  find bar, clipboard, and following links.

Rules for all tools:

- **Opening:** from the command palette, from the right-click menu ("open
  files here", "open git here"), or from any shell. The starting folder
  defaults to the focused pane's current folder.
- **Talking to the core:** tools use the socket API to ask Liska to act, for
  example to open a file in a neighbouring pane.
- **Restore:** a tool pane records its subcommand and path and is rerun in
  place on session restore.
- **One look:** tools read colours and key bindings from Liska's config file.
  There are no per-tool settings files.
- **Isolation:** a tool crashing closes only its pane.

#### File manager (`liska files`)

- Local folders only.
- Browse, preview, create, rename, copy, move, delete. In termide the app
  shell performs these operations and their conflict dialogs, not the panel,
  so about 4,000 to 5,000 lines of that app code are ported into the tool
  host. This makes the file manager the largest tool milestone.
- Browsing into archives (zip, tar) is kept. termide's file code depends on
  it and it cannot be dropped cleanly.
- Git status marks on entries.
- Enter on a file opens it in a neighbouring pane using the "open file" rule
  in 6.3; a separate "preview" action renders markdown.
- Not included: SFTP, FTP, SMB, NFS and the password vault. These remote
  backends are switched off through termide's build features.

#### Git status (`liska git`)

- Changed-files tree for the repository containing the starting folder.
- Stage, unstage, discard, commit.
- Selecting a file opens its diff in a neighbouring pane.
- Every `git` invocation is hardened against hostile repository config:
  at minimum `core.fsmonitor`, `core.hooksPath`, external diff and pager
  settings are neutralised, and no repository-supplied program is run.
- Not included in version 1: push, pull, commit log, branch graph. Push and
  pull are done from a shell pane, so the tools handle no credentials.

#### Markdown and file viewer (`liska view`)

- Renders headings, lists, tables, links, and code blocks with syntax
  highlighting.
- Reloads when the file changes on disk.
- A clicked local link opens in the same pane.
- Non-markdown text files are shown as plain highlighted text.
- Not included in version 1: Mermaid diagrams, HTML rendering.

#### File editor (`liska edit`)

- Syntax highlighting, search, save, git change markers.
- LSP, debugger and outline are not available. Their code stays in the
  vendored editor but the host never activates it; removing it would mean
  editing about 25 files. The cost is size in `liska-tools`, not the core.

### 6.3 Opening files

**Which editor.** "Open file" picks the editor in this order:

1. the `editor` setting in Liska's config
2. `$VISUAL`
3. `$EDITOR`
4. the built-in tool: `liska edit` once it exists (M8), `liska view` before
   then

On Windows the environment variables are rarely set, so the built-in tool is
the normal default there. Liska never falls back to Notepad or searches for
installed editors. Users can keep an external editor permanently.

**Read-only hint.** When `liska view` is used as the fallback because no
editor exists yet, it shows a one-line hint that the file is read-only and
how to set an editor.

**Markdown.** "Open" on a `.md` file follows the editor rule like any other
file. A separate "preview" action renders it in `liska view`.

**Where the file opens**, when opened from a file manager or git pane:

- **First open:** Liska splits to the right of the tool pane and gives the
  new pane about 70% of the width.
- **Later opens:** the tool pane remembers the pane it opened and reuses it,
  telling the built-in editor or viewer over the socket to switch file. It
  never reuses a pane it did not open. If the remembered pane was closed,
  the next open splits again.
- **Unsaved changes:** a built-in editor with unsaved changes is never
  replaced and never prompts; the new file opens in a new tab beside it.
- **External editors:** they cannot be told to switch file, so each file
  opens in a new tab in that same area.

### 6.4 Tool panes for WSL folders

On Windows, when a tool is opened from a pane running a WSL profile, its
folder is a Linux path. In version 1 the tool runs on the Windows side
against the `\\wsl$\<distro>\...` path, so nothing needs installing inside
the distro. For those folders the git pane, and git marks in the other
tools, call git through `wsl.exe` so results are correct. File access over
that path is slower than native.

### 6.5 Command palette

A palette lists every Liska action with its key binding and runs the selected
one. It is opened with a prefix-key binding. Liska does not add direct
shortcuts such as `Ctrl+P`, because they would collide with programs running
in panes.

### 6.6 Drag-and-drop pane arrangement

**Starting a drag.** A pane's title row cannot be the handle on its own: for
a pane below a split that row is the resize handle, and some panes have no
top border. A pane drag therefore starts in one of two ways:

- Alt plus left-drag anywhere on the pane. This works without borders and
  when the program in the pane uses the mouse itself. The modifier is
  configurable.
- A plain left-drag on the pane's title text, where a title is shown. The
  rest of the border stays the resize handle.

**Drop zones.** While dragging, the pane under the pointer shows zones:

- an edge (left, right, top, bottom): dock the dragged pane on that side
- the centre: swap the two panes
- a tab: move the pane to that tab

Releasing outside any zone, or pressing Esc, cancels.

**Edge cases.**

- Dragging is disabled while a pane is zoomed.
- Dragging the last pane out of a tab closes that now-empty tab.
- If another client changes the layout during a drag, the drop is rejected
  rather than applied to a stale layout.
- Popup panes can be neither dragged nor used as drop targets. They sit
  outside the layout tree by design.
- With several clients attached, the layout is shared but each client has
  its own active tab. When one client drags a pane to another tab, the
  other clients stay on their own tab and see the pane leave or arrive.

**What exists and what is new** (from reading herdr's layout code):

- Exists: the layout is a binary split tree; swap (`pane.swap`) and move to
  another tab (`pane.move`) keep the running program alive; mouse gestures
  and overlays are handled in the client, with tab-reorder drag as a model.
- New on the server: docking within the same tab (refused today), and left
  and top as sides (only right and down exist). This extends `pane.move`.
- New on the client: the drag gesture, zone calculation, the zone highlight
  overlay, and sending the title text's position to the client.

## 7. Security requirements

- Items removed in section 5 stay removed.
- Hardened `git` calls as listed under the git pane; the same rule applies to
  git status marks in the file manager and change markers in the editor.
- The API socket stays reachable only by the same user. The socket file,
  session state and logs are created with owner-only permissions.
- Raw input is never written to logs.
- Opening or browsing a folder must never execute code from it.
- **Loading images from files is off by default.** The terminal image
  protocol has three ways to load an image from the machine rather than
  inline: by file path, from a temporary file, and from shared memory.
  Ghostty ships with all three off; herdr switches all three on whenever
  images are enabled, with no setting. With them on, program output can
  learn whether any user-readable file exists and its exact size, and the
  temporary-file variant deletes the file it reads. No path was found for
  file contents to reach the program. Liska adds one setting covering all
  three, off by default. Images sent inline keep working.
- **Engine patches are reviewed.** herdr's six patches to Ghostty were
  reviewed on 2026-12-18. Four are benign additions, one is a build fix, and
  one fixes a crash that program output could trigger. The file-snapshot
  patch is only reachable through the file-loading variants above, so it is
  inactive under Liska's default. Not checked in that review: whether
  opening a named pipe through the file variant can hang, and Windows paths.
- **Engine comparison is repeatable.** A script repeats the file-by-file
  comparison with upstream Ghostty, and is run whenever the vendored engine
  is updated.

## 8. Naming, config and layout of the project

- **Binaries:** `liska` (core) and `liska-tools` (all tool panes), installed
  side by side
- **Config:** `~/.config/liska/` on Linux and macOS, `%APPDATA%\liska\` on
  Windows. Liska does not read herdr config files and can be installed beside
  herdr.
- **Repository:** `~/w/terminals/liska`, one git repository. The core is at
  the root. The tool host is in a `tools/` Cargo workspace, with termide
  vendored under `tools/vendor/termide`. `SPEC.md` and
  `NOTICE` are at the root.
- **Development:** Linux build in WSL at the path above; a second checkout on
  the Windows side, under `C:\w\terminals`, for the native Windows build and
  testing.
- **Windows toolchain:** Rust through `rustup`, Zig 0.16.0, and Visual
  Studio Build Tools. The 2019 edition is confirmed to work.
- **Windows console component:** herdr's official packaging bundles a
  pinned Microsoft console component (ConPTY) using a script that needs
  Python 3.10 or newer. Development uses a plain `cargo build`, which runs
  on the version built into Windows. Bundling is deferred along with
  installers.

## 9. Testing

- herdr's existing test suite keeps passing after each change.
- The vendored termide crates keep their own tests, and the tool host has
  tests for each tool it wraps.
- Each new feature (profiles, tool launch, command palette, drag-and-drop)
  has tests.
- CI runs on Windows and Linux once a remote repository exists.

## 10. Milestones

| # | Milestone | Done when |
|---|---|---|
| M0 | Baseline | Done: herdr builds and is measured on Linux and Windows (section 2.1) |
| M1 | Renamed fork | `liska` builds and runs on Windows and Linux; section 5 removals are complete; the agent-program search runs after startup and cold start is under 500 ms; the server accepts clients immediately; loading images from files is off by default; a Windows console test harness exists and Windows reattach and memory are measured; the engine comparison script exists; tests pass |
| M2 | Shell profiles | Detection, config list and picker work; PowerShell, Git Bash and a WSL distro run side by side |
| M3 | Agent panes | Agent harnesses run with status in the sidebar, as in herdr, under the new name and config paths |
| M4 | Markdown viewer | `liska view` works with live reload; the shared tool host, tool launch, restore and shared theme are proven on this tool; the two termide patches are in place; the tool limits in 2.2 are met |
| M5 | Git status | `liska git` works with hardened git calls, commit dialogs in the tool host, and opens diffs |
| M6 | File manager | `liska files` works, including copy, move, delete and rename, and opens files in a neighbouring pane |
| M7 | Drag-and-drop | Dock, swap and move-to-tab work with the mouse |
| M8 | Editor | `liska edit` works with LSP, debu  gger and outline inactive |

Follow-ups after version 1, in order:

1. Named layout files that open a set of panes in one step (the zellij
   idea).
2. Running a Linux `liska` inside a WSL distro for tool panes, replacing the
   `\\wsl$` path approach in 6.4.

## 11. Out of scope for version 1

- Built-in AI agent (termide's agent is not ported)
- LSP and debugger (present in vendored code, never activated)
- Remote file systems and the password vault
- Git push and pull from the git pane
- Database client
- Web client or web server
- Floating panes
- Third-party plugins
- Installers and auto-update
- Languages other than English
- Direct (non-prefix) shortcut scheme

## 12. Open items

Resolved on 2026-12-18:

- **Performance limits:** herdr was built and measured on Linux and Windows;
  section 2.1 holds the numbers.
- **Cause of the slow cold start:** found by tracing the server; it is the
  agent-program search on `PATH`, not a fixed wait (section 2.1).
- **Cost of the termide port:** established by reading the code and by
  running two panels in a trial host (sections 2.2 and 6.2).
- **herdr's layout operations:** confirmed by reading the layout and mouse
  code, including multi-client behaviour and popup panes (section 6.6).
- **Vendored libghostty:** matches official Ghostty plus the six documented
  patches (section 3), and the patches have been reviewed (section 7).

Still open:

- **Windows reattach time and visible-window memory.** Both wait for the
  console test harness in M1.
- **Git pane and file manager in the tool host.** Neither has been tried.
  They need dialogs, which the trial host did not implement, and the file
  manager needs termide's file operations ported.
- **Whether a tool reaches 150 ms** once syntax rules load per language. The
  patch does not exist yet.
- **What the bundled console component fixes on Windows.** Development uses
  the version built into Windows, and the differences are not known.
- **The estimates in the start-time fixes.** "Under 100 ms" for reattach is
  an estimate, and the cold-start fix was shown only by trimming `PATH`, not
  by changing the code.
- **Tool measurements on Windows.** The trial host was built and measured on
  Linux only.
