# Liska specification

Status: version 1 feature set built, 2026-12-18 (draft 5). Agreed in a design
interview, then implemented. Section 10 says what is done and how it was
checked; section 12 lists what is not.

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

Limits apply to the core multiplexer alone and are set per platform: the
value measured for unmodified herdr v0.9.5 plus 10%, or a firm target where
one is given. Release builds; Liska measured on 2026-12-20, herdr on 2026-12-18.
Linux is WSL2; Windows is native.

| Linux | herdr | Limit | Liska |
|---|---|---|---|
| Binary size | 32.2 MB | 35.4 MB | 29.8 MB |
| Idle memory, ten panes, one client | 50 MB | 55 MB | 50 MB |
| Cold start, interface drawn | 1.9 to 2.1 s | 500 ms | 57 ms |
| Reattach, ten panes, screen complete | about 265 ms | target under 100 ms; at most 290 ms | 18 ms |

| Windows | herdr | Limit | Liska |
|---|---|---|---|
| Binary size | 27.5 MB | 30.4 MB | 25.1 MB |
| Idle memory, ten panes, one client | 47.8 MB | 52.6 MB | 51.2 MB |
| Cold start, interface drawn | 455 ms | 500 ms | 347 ms |
| Reattach, ten panes, screen complete | 130 ms | target under 100 ms; at most 143 ms | 113 ms |

- Memory counts the Liska processes only, not the programs running in panes.
- Linux memory is resident memory. Liska's own part of it is always 14 MB; the
  rest is the program file, of which Linux keeps more or less mapped. The same
  program usually shows 49 to 51 MB and now and then 33 MB, which is what an
  earlier version of this table said. The build of 2026-12-18 shows the same.
- The Windows numbers come from `scripts/smoke/measure.py`, with both
  programs in the same pseudo-console. They replace earlier ones taken with a
  minimised window, which Windows gives less memory. About 50 ms of each
  Windows time is the console host itself.
- The Linux herdr column was measured with an earlier script; the Linux
  Liska column with `measure.py`.
- Windows memory is close to its limit, and Windows reattach misses the
  100 ms target while holding the line.

What made the difference:

- **Cold start.** herdr's server searched every folder on `PATH` for 13 agent
  programs before it opened its socket. That now runs in the background, and
  lists each folder once. The test machine's `PATH` has 96 entries, most of
  them slow ones on `/mnt/c`.
- **Reattach.** On Linux the server now wakes when a client connects instead
  of looking every 250 ms, without polling when idle. The Windows accept path
  already used a thread and is unchanged.

### 2.2 Tool limits

Each tool pane is a separate process with its own budget: first full screen
under 150 ms, idle memory under 40 MB, and `liska-tools` under 45 MB.

| Tool | Start, Linux | Start, Windows | Idle memory, Linux |
|---|---|---|---|
| view, page with code | 28 ms | 150 ms | 18.4 MB |
| edit, 2,000-line source | 33 ms | 155 ms | 14.2 MB |
| files, 2,000 entries | 17 ms | 229 ms | 9.2 MB |
| git, 200 changed files | 39 ms | 698 ms | 9.3 MB |

Binary size: 36.8 MB on Linux, 37.6 MB on Windows. The idle memory is from
2026-12-18, the rest from 2026-12-20.

- **Linux meets every budget.** The one exception found is a Haskell file,
  whose syntax rules alone take 260 ms to load.
- **Windows misses the start budget.** Printing the tool's help text already
  takes about 130 ms there: loading a 37 MB program plus the console. View
  and edit add about 20 ms to that. The git pane starts some 15 git commands
  one after another, which is slow on Windows.
- **Binary size is mostly grammars.** About 22 MB is the syntax grammars for
  roughly 25 languages, loaded one language at a time.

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

#### Servers from the SSH config

- **The list:** after the profiles, the picker lists every `Host` of
  `~/.ssh/config` (on Windows `%USERPROFILE%\.ssh\config`), following
  `Include`, in the order of the file, as `web1 (ssh)` running `ssh web1`.
  Patterns (`Host *`, `web-*`, `!old`), names with blanks and names starting
  with `-` are not servers and are left out. A profile of the same name in
  the config file wins.
- **Read live:** the SSH config is read each time the list is needed, and its
  hosts are never written to Liska's config file.
- **Connecting is ssh's:** Liska reads only the names. The user's `ssh`
  program connects, with its keys, agent, jump hosts and `known_hosts`;
  Liska holds no password or key. `[ssh] program` names another program,
  `[ssh] hosts = false` leaves the servers out.
- **Names:** a pane is called after its server, and so is a tab that it
  names: when started from a server entry, and while an `ssh` typed in a
  shell runs, read from that process's command line.
- **Tools:** the file manager and git show this computer. Opened from a pane
  on a server, they say so first.
- **Lost connections:** a pane from a server entry runs `ssh` through the
  hidden `liska ssh-session`. When `ssh` ends with 255 (the connection failed
  or dropped) the pane stays, says so and connects again on enter, never by
  itself; any other end of `ssh` (the user left) closes it. After a restart
  it waits for enter before it connects, so several panes do not ask for a
  password at once. Meanwhile the panel's tree shows "not connected": the
  helper says connected or waiting with the private sequence `OSC 7502`. Liska
  runs the helper only when it is itself the `liska` program; an `ssh` typed
  in a shell is the shell's, and gets no such screen.
- **Commands:** `--ssh HOST` on `pane split`, `tab create` and `workspace
  create` connects to any host, in the SSH config or not; `--profile
  "web1 (ssh)"` works too. A host starting with `-` is refused, since `ssh`
  would read it as an option.
- **Problems:** a line Liska cannot read is skipped, and `liska config check`
  and `liska profiles list` name it.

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
  place on session restore, by the `liska-tools` of the Liska that restores it.
- **One look:** tools read their colours from Liska's config file, and an open
  tool repaints itself when the theme in it changes. There are no per-tool
  settings files. Their keys are termide's defaults: Liska's
  `[keys]` are multiplexer keys, with nothing to map onto a tool.
- **One frame:** a tool draws a title row and a hint row and leaves the frame
  to the pane. The title row is a filled bar while the pane has the keyboard
  and plain muted text otherwise. Run outside Liska, a tool draws its own
  frame.
- **Hints:** the bottom row names the main keys. Hints that do not fit are
  left out whole, and `? help` (F1 in the editor) stays and lists every key.
- **Width:** a tool pane is at least 32 columns wide where the window allows
  it, taken from the panes beside it, which keep at least 24 of theirs.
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

- Changed-files tree for the repository containing the starting folder,
  in lists as VS Code's Source Control: **Merge Changes** (files with
  conflicts, while a merge waits), **Staged Changes**, **Changes**. A list
  other than Changes is shown only when it holds something. Each file ends
  with its letter: `M`, `A`, `D`, `R`, `U` for a new file, `!` for a conflict.
- **New files** are in Changes, marked `U`, as VS Code has them by default;
  `[git] untracked = "separate"` gives them a list of their own, `"hidden"`
  leaves them out, and a change shows at once. A folder git calls wholly new
  is one folded line that says how many files it holds (`/.claude · 12
  files`) and opens like any other. `t` switches to a flat list that names
  each file's folder after it.
- **Several files at once:** `space` or `Insert` selects the row's files and
  moves down, `shift+↑↓` selects while moving, `ctrl+a` selects all, `esc`
  none; with the mouse, `ctrl+click` adds a row and `shift+click` a range,
  and a plain click chooses one row. A selected file is marked `+`. `s`, `u`,
  `d` (or `backspace`), `i` and `e` act on the selection, or on the cursor's row: a
  folder's files, a header's list. Stage takes what can be staged, unstage
  what is staged.
- **One bar of actions** on the bottom row, each with its key, drawn by the
  tool host: `[s Stage] [u Unstage] [d Discard] [c Commit] [m More]`, or what
  the selection takes (`[s Stage 3] [d Discard 3] [i Ignore 1] [esc Clear]`).
  A narrow pane drops the less important words first. Each list's header has
  `[+]` and `[×]` (stage or discard all of it) or `[−]` (unstage all), and the
  cursor's row `[+]` or `[−]`, `[×]` and `[¶]`. The bar, the buttons and the
  box draw only characters every common font has (Consolas among them). `m` opens `… More`; a
  right-click on a file opens the menu of the selection, or of that file when
  it is not selected. While the pane shows a repository, Liska sends it the
  right-clicks inside it (`liska pane input --right-click pane`); the frame
  keeps Liska's pane menu, and the pane gets it back when the tool ends.
- **Discard asks first**, plainly for changes to known files, more strongly
  for new files, which are deleted ("They are not in git and will be lost for
  good"), and with a choice when both are. Discard all keeps new files unless
  that choice says otherwise; nothing runs `git clean` unasked. A staged new
  file is only unstaged.
- `i` adds new files to `.gitignore` with anchored lines (`/notes.txt`), a
  wholly new folder as one (`/.claude/`).
- **The commit message box** is at the top, as in VS Code, with
  `[√ Commit ▾]` beside it. `c` or a click goes into it; `enter` starts a new
  line; `ctrl+enter`, or `tab` and `enter` on the button, commits what is
  staged. `esc` leaves it and keeps the text as a draft while the pane is
  open; after a commit it stays, empty, for the next one. `↑` in the empty box
  brings back earlier messages: this pane's commits, then the repository's
  last ones. In a pane narrower than 60 columns writing gets the whole tab.
- **Smart commit:** with nothing staged, Commit asks first, then stages the
  selected files, or all the changes, and commits ("Nothing is staged. Stage
  all 12 changes and commit?"). Conflicts are not staged that way.
- **The `▾` menu:** Commit, and Amend last commit, which keeps the commit's
  message unless the box has one. Amending a commit its upstream holds
  already asks first: a normal push will be refused afterwards.
- **The remote:** `p` (`[p Remote]` on the bar) opens a menu, and one more
  key acts: `s` or `enter` syncs (pull, then push), `d` pulls (merge or
  rebase, as git is set up), `u` pushes, `f` fetches. No single key and no
  capital letter reaches the remote, so Caps Lock cannot push. `f` alone
  fetches too. The button at the end of the top row syncs: `[Sync ↓1 ↑2]`
  with what waits and what is ahead, or `[Publish]` for a branch with no
  upstream, which pushes it with `-u`, to its one remote or to the one the
  user picks; a commit alone (detached HEAD) has neither. `Commit & Push` and
  `Commit & Sync` are in the `▾` menu. While one runs the bar says `Pushing…
  3 s · esc cancels`; cancelling ends git and what it started, and so does
  closing the pane. The pane fetches when asked; `[git] autofetch = 5` fetches
  every 5 minutes, quietly, and gives way to what the user asks. No force
  push. What git refuses is shown in its own words, in a box.
- **Signing in is git's own:** ssh-agent, Git Credential Manager, the helpers
  of the user's own settings. Git's questions are turned off (no prompt, ssh
  in `BatchMode`), so Liska never sees a password; when git needs to ask, or
  is not let in, the box that says so offers `[Run in a shell pane]`, which
  opens one below in the repository and runs the command there.
- **A pull with conflicts** fills Merge Changes; the box and the list's header
  offer `[Abort merge]` (or `[Abort rebase]`), as does `… More`.
- **Branches:** `b` opens the branch list; picking a branch switches to it (a
  remote one gets a local branch). Typing a name no branch has offers `+
  Create branch name`, which makes it from where the working copy is and
  switches; the changes come along. When changes are in the way of a switch,
  the pane offers "Stash and switch". `… More` has Stash changes, Pop stash
  and Apply stash.
- **A folder in no repository** says so and offers `[Initialize repository]`
  (`i`); any other key closes the pane.
- `enter` on a file opens its diff in a neighbouring pane.
- The pane is Liska's own crate, `tools/liska-git-pane`, started from
  termide's git status panel.
- Looking at a repository never writes to it (`--no-optional-locks`), so a tool
  that watches for changes does not see its own.
- Every `git` invocation is hardened against hostile repository config:
  at minimum `core.fsmonitor`, `core.hooksPath`, external diff and pager
  settings are neutralised, and no repository-supplied program is run. For
  push, pull and fetch that also means: no hooks on either side (a push to a
  repository on this computer runs its side without them), no submodules, no
  `ext::` URLs. The user's own settings are used as they are. When the
  repository's own settings name a program for them (`core.sshCommand`,
  `core.askPass`, `credential.helper`, `remote.<name>.receivepack`..., as
  `git config` without `--global` writes them), the pane shows each with its
  value and asks once: `[Use it]`, `[Run in a shell pane]` or `[Cancel]`. The
  answer holds for that repository until the pane closes.
- Looking never reaches a remote: every git command but fetch, pull and push
  runs with no transport allowed, so a repository marked as a partial clone
  cannot make a status read fetch through a program it names. The sidebar's
  own git calls follow the same rule. Missing objects of a real partial clone
  are not fetched by the tools.
- The working copy is the folder that holds `.git`, whatever the repository's
  `core.worktree` says; a submodule is never looked into under its own
  settings; a remote whose name is not plain (letters, digits, `. _ / + @ -`,
  not starting with `-`) is left out.
- Not included in version 1: commit log, branch graph, deleting, renaming and
  merging branches, force push.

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

1. the `editor` setting under `[tools]` in Liska's config (`"builtin"` forces
   the built-in editor)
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
  new pane about 70% of the width, but leaves the tool at least 32 columns
  and gives the new pane at least 40.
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
tools, call git through `wsl.exe` so results are correct (Git for Windows refuses
those repositories). File access over that path is slower than native; the
git pane fills in about 2 seconds.

The pane's current Linux folder is found inside the distro: the pane's
processes carry a marker in their environment, so this works with any shell.
If the distro does not answer within 5 seconds, the tool opens at its root.

### 6.5 Command palette

A palette lists every Liska action with its key binding and runs the selected
one. It is opened with a prefix-key binding. Liska does not add direct
shortcuts such as `Ctrl+P`, because they would collide with programs running
in panes.

It starts with the actions last run from it, then everyday actions. Those
that close or clear something are always at the end, so that Enter on a
freshly opened palette never loses work. Keys are shown as they are pressed
(`ctrl+b v`), here, in the key help and in the right-click menus.

Default keys added by Liska, all after the prefix (`ctrl+b`): `a` command
palette, `f` files here, `shift+v` split with a profile, `shift+c` new tab
with a profile. "Open git here" has no default key; it is in the palette and
the right-click menu.

The right-click menus list their items in groups with their keys, and what
closes or deletes comes last.

### 6.6 Drag-and-drop pane arrangement

**Starting a drag.** A pane's title row cannot be the handle on its own: for
a pane below a split that row is the resize handle, and some panes have no
top border. A pane drag therefore starts in one of two ways:

- Alt plus left-drag anywhere on the pane. This works without borders and
  when the program in the pane uses the mouse itself, which therefore no
  longer receives Alt plus left-drag. The modifier is `ui.pane_drag_modifier`;
  `"none"` switches this way off.
- A plain left-drag on the pane's name in its frame. Every framed pane has one
  (6.8). The rest of the border stays the resize handle.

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

### 6.7 Sidebar, agents and colours

- The sidebar collapses by itself in windows narrower than 90 columns
  (`ui.sidebar_auto_collapse_width`, 0 turns it off). `ctrl+b b` opens it
  there; that choice does not carry over to wide windows.
- **One card per workspace:** a round frame with the workspace's name and, right
  of it or in the bottom line when there is no room, its Git branch. Orange is
  the active workspace, red one with an agent that needs the user.
- **An open card is a tree:** the panes, called as in their frames, under the
  name of their tab if somebody has given it one. Panes that share a tab without
  a name are held together by a line, `┌` to `└`; a tab's number is shown
  nowhere. Only a pane with an agent has a circle. Shells of one name show their
  folder when it differs.
- **Every other pane has an icon** for what runs in it, in front of its name:
  a shell its prompt's last character (`$` for bash and its kind: zsh, fish,
  Git Bash, WSL; `>` for PowerShell and cmd, by the program the pane was
  started with), `↔` a server (grey while it is not connected), `±` git, `≡` the
  file manager, `¶` the editor and the viewer, `≠` a diff. These characters are
  one column wide in every font. `[ui] icons = "nerd"` shows Nerd Font icons
  instead (a terminal, a server, a git branch, a folder, a pencil, an eye), for a
  terminal that uses a Nerd Font; `"off"` shows none. The colour comes from the
  theme, and the shape alone tells the kind. A line too narrow for an icon and
  a name shows the name only. Beside a server's grey icon, "not connected"
  shows only when it fits whole; without icons it is shortened instead.
- **The circle says what the agent does**, without a word beside it: `●` needs
  the user, `◐` working, `◉` done and not looked at yet, `○` idle. Each has a
  shape of its own, so that a state is never shown by colour alone, and is the
  same wherever Liska shows a state. Ticks and crosses are not used for agents.
  The help (`ctrl+b ?`) explains them. Words that a program sets itself for a
  state are shown.
- **A folded card** lists its agents and how many windows there are.
- The active card is open and the others are folded. The mark before the name
  opens or folds one by hand; that choice stays, also after a restart.
- A second line appears only for an agent that needs the user, with its title,
  or where a program's own words have no room beside its name.
- **One click** goes to a pane, a tab or, anywhere else on a card, its
  workspace. A right-click on a line opens the menu of that tab or pane. The
  line of the focused pane is filled, and scrolled into view.
- **By key:** in navigate mode up and down go through every line, enter goes
  there, and space folds or opens the card. Left and right still move between
  the panes on screen.
- The top line of the frame says how many agents need the user, in view or not.
  A click goes to the next one. In the bottom line: new workspace, menu, hide
  the sidebar.
- Cards are put in order by dragging their frame, name or free space. Panes
  cannot be dragged in the tree.
- Worktrees of a repository are cards that stand in under its own. Its menu
  hides them; the bottom line of its card then says how many, and the most
  urgent state among them.
- A folded card lists its agents in the order of their panes, or by urgency:
  the menu and `ui.agent_panel_sort` choose. A tree keeps the order of its tabs.
- The sidebar has the frame of a pane and the background of the file manager and
  the other tools (`panel_bg`); `sidebar_bg` gives it another. The frame is orange while the keys go to the
  sidebar. Its right side is the handle that changes the width. The hidden
  sidebar is too narrow for a frame and has a line.
- The hidden sidebar shows each workspace's number with a mark for every agent.
- Muted text (hints, keys, second lines) has a contrast of at least 4.5 to
  its background in every built-in theme whose own text leaves room for it.
  Frames of panes without the keyboard keep a quieter grey.

### 6.8 Liska's own look

Liska does not look like herdr. The name is Czech for fox (*liška*), and the
look follows it.

- **Colours:** the default theme is `liska`, orange and black, taken from a
  photo of a fox in the snow: sunlit fur for the accent, the black legs behind
  bars, dialogs and tools, fur in the shade for quiet frames, the tail and ears
  for muted text, the white cheeks for text. `liska-light`, its sibling for
  `auto_switch`, is the same fox on the snow. The photo has no green, red or
  blue; those are added, softened to sit next to the fur. Every text colour of
  both themes has a contrast of at least 4.5 on every background of the theme.
- **Background:** shells and the frames around them have the terminal's own;
  the sidebar, the tab bar, dialogs and tools have the theme's. A light theme
  paints its own background everywhere, and so does a dark theme in a terminal
  known to be light; otherwise dark text would stand on a dark background.
  `panel_bg = "reset"` prevents it.
  - Programs wrote their colours for the terminal's background. Where one has a
    contrast below 4.5 on the painted one, it is made darker (or lighter) in its
    own hue until it has that; white and grey go towards the theme's text.
    Colours on a background that the program set itself stay.
  - A program that asks for the background (OSC 10 and 11, the light or dark
    report) is told the painted one, and is told again when the theme changes.
  - The terminal's own margin around Liska keeps the terminal's colour.
  `src/backdrop.rs` decides and paints.
- **Looking at themes:** going through the list in the settings shows each theme
  at once everywhere: in the window, in the frames of the panes, which the
  server draws, and in open tools. Nothing is saved until one is chosen; escape
  or closing the window goes back (`server.preview_theme`).
- **Orange** marks what has the focus or is selected, and headings and links in
  the viewer; working, done and needs you keep yellow, green and red. The other
  built-in themes stay available.
- **Frames:** one frame everywhere, with round corners and the name of what is
  inside in its top line: panes, the sidebar, dialogs, lists, menus and the
  tools' dialogs. `src/ui/frame.rs` draws it. A pane that is alone in its tab
  has it too; `ui.pane_borders = "auto"` leaves it out there.
- **Panes** are named after what runs in them: the name given by hand, else
  the agent, the tool, or the shell profile (`ui.pane_titles`). The name is the
  handle for moving the pane (6.6).
- **Sidebar:** a card per workspace with the tree of its tabs and panes (6.7).
- **Tabs** stand in one row, with thin lines between them. A tab is called
  after the pane used last in it: the agent, the tool or the shell, and a plain
  shell in another folder than its workspace's after that folder. A name given
  by hand wins; an empty one takes it back. Behind the name stands the most
  urgent state of the agents in the tab, as a circle (6.7).
  - The lines lie at the edges of the cells, so that a fill reaches them. No line
    above or below takes a row from the panes.
  - Only the open tab is filled, from edge to edge, with the accent colour; the
    others are plain text. It has a `×` that closes it.
  - Closing a tab always asks first, by its `×`, its menu or a key, as each is
    easily hit by mistake (`ui.confirm_close`). The question says what would be
    lost: unsaved changes, an agent that works or needs the user, or else how
    many windows there are.
  - `ctrl+b` `1` to `9` go to a tab by its place; the number is not shown.
  - A double click renames a tab. New tabs open without a question
    (`ui.prompt_new_tab_name`).
  - Where they do not all fit, long names get shorter, the open one's never;
    only then the tabs scroll.
- The buttons of Liska's own dialogs are pills.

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
- **Repository:** one git repository. The core is at the root. The tool host
  is in a `tools/` Cargo workspace, with termide vendored under
  `tools/vendor/termide`. `SPEC.md` and `NOTICE` are at the root. The website is
  a repository of its own, `liska-dev/liska-dev.github.io`; it has copies of the
  logo and the README's pictures.
- **Development:** in WSL. The Windows programs are cross-built there for
  `x86_64-pc-windows-msvc` and tested on Windows itself.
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
- Browser tests (`e2e/`, Linux) run the built programs in a terminal inside a
  web page and use them with real keys and a real mouse. The `liska-tester`
  agent and `liska-e2e` skill in `.claude/` run them and try features live;
  the skill's `features.md` lists what each test covers and what none does.
- CI runs on Windows and Linux once a remote repository exists. It does not
  run the browser tests yet.

## 10. Milestones

| # | Milestone | State | Checked by |
|---|---|---|---|
| M0 | Baseline | Done | herdr built and measured on both platforms |
| M1 | Renamed fork | Done | Test suites on both platforms; limits in 2.1; engine comparison script |
| M2 | Shell profiles | Done | PowerShell 7, Windows PowerShell, cmd, Git Bash and Ubuntu (WSL) each ran a command in their own pane on Windows |
| M3 | Agent panes | Done on Linux | A stand-in for Claude Code: detection, sidebar, hook install, hook reaching the server. Not run with a real agent, nor on Windows |
| M4 | Markdown viewer | Done; start budget missed on Windows | End-to-end check on both platforms |
| M5 | Git status | Done; start budget missed on Windows | End-to-end check on both platforms; hostile-repository test on Linux |
| M6 | File manager | Done; start budget missed on Windows | End-to-end check on both platforms; hostile-repository test on Linux |
| M7 | Drag-and-drop | Done | Simulated mouse events, the real command line, and browser tests with a real mouse pointer on Linux |
| M8 | Editor | Done; start budget missed on Windows | End-to-end check on both platforms; no LSP or debugger process starts |

The end-to-end checks are `scripts/smoke/tool_panes.py` (both platforms) and
`scripts/smoke/agents.py` (Linux).

Follow-ups after version 1, in order:

1. Named layout files that open a set of panes in one step (the zellij
   idea).
2. Running a Linux `liska` inside a WSL distro for tool panes, replacing the
   `\\wsl$` path approach in 6.4.

## 11. Out of scope for version 1

- Built-in AI agent (termide's agent is not ported)
- LSP and debugger (present in vendored code, never activated)
- Remote file systems and the password vault
- Force push, and deleting, renaming or merging branches from the git pane
- Database client
- Web client or web server
- Floating panes
- Third-party plugins
- Installers and auto-update
- Languages other than English
- Direct (non-prefix) shortcut scheme

## 12. Open items

- **Try it by hand.** A real agent (Claude Code, Codex) and daily use have
  not happened yet. Dragging panes is tested with a real pointer in a browser
  terminal, not yet in Windows Terminal.
- **Tool start on Windows.** All four tools miss the 150 ms budget. Options:
  a smaller binary (fewer grammars), fewer or parallel git commands, or a
  separate Windows budget.
- **Windows memory** is 1 MB under its limit.
- **Agent status on Windows** under the new name has not been run.
- **Tool memory on Windows** has not been measured.
- **Hostile-repository tests** run on Linux only; they use shell scripts.
- **macOS** has not been built.
- **CI** is written (`.github/workflows/ci.yml`) but has never run. It is
  started by hand on GitHub.
- **What the bundled console component fixes on Windows.** Development uses
  the version built into Windows, and the differences are not known.
- **Leftovers of remote mode:** the client still has an "endpoint" layer with
  one local endpoint, and one unused clipboard-image message remains in the
  client-server protocol.
- **Drag indicator:** the drop zone is highlighted, the pane being dragged is
  not.
