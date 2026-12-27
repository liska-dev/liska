<p align="center">
  <img src="assets/banner.png" alt="Liska, Czech for fox: a light terminal for shells, agents and files" width="820">
</p>

**Liska** (from *liška*, Czech for fox 🦊) is a light terminal multiplexer. Every
window is a terminal pane, and a pane can run a shell, a coding agent, or one of
Liska's own tools: file manager, git status, editor and markdown viewer. Close
the terminal and everything keeps running; start `liska` again and it is all
still there.

**[Try a small version in your browser](https://liska-dev.github.io)** on Liska's
website. It draws what Liska draws, character by character; only the shell, the
agent and the files in it are pretend.

**[Read the tutorial](https://liska-dev.github.io/docs/)**: every feature, with
pictures, from the first start to your own keys.

![Liska with a shell, an agent, the file manager and a rendered README side by side](assets/hero.png)

> **Status: early development.** Liska works on Windows and Linux and has had
> little daily use; macOS builds exist but are untested. [What works and what does
> not](#status) is below.

## What it does

### 🦊 Keeps an eye on your agents

Every workspace is a card in the panel on the left. A window with an agent in it
has a circle there:

| | The agent |
|---|---|
| `●` | needs you; its card turns red |
| `◐` | is working |
| `◉` | is done, and you have not looked yet |
| `○` | is idle |

The top of the panel counts all agents that need you. Click the count to go to
the next one. An agent that reports a title for what it needs shows that in its
card too. Liska recognises more than twenty agent programs, among them Claude
Code, Codex, Gemini CLI, Copilot, Cursor and opencode.

### 🌲 Every window, one click away

The card of the workspace you are in is a tree of its windows, under the names
of tabs you have named. An icon tells what runs in each: `$` a shell like bash, `>` PowerShell, `↔` a server,
`±` git, `≡` the file manager, `¶` the editor; with a Nerd Font, `[ui] icons = "nerd"`
shows real pictures. Click a line to go there, or right-click it for its menu. With the keys, `ctrl+b` `w` and
the arrows walk through them all. The other cards are folded; `▸` opens one, and
Liska remembers that. `+ new` at the bottom of the panel, or `ctrl+b` `shift+n`,
makes another workspace.

![Four workspaces in the panel: the open one is a tree with two tabs, and the folded ones show an agent that is done, one that asks something and one that is idle](assets/tree.png)

Drag the right side of the panel to make it wider. `ctrl+b` `b` turns it into a
narrow strip and back; in a terminal narrower than 90 columns it is a strip from
the start.

### 🔖 Tabs that name themselves

A tab is called after what runs in it: `files`, `claude ◐`, or the folder a
shell has gone to. Double-click a tab to give it a name of your own, drag it to
move it, and close it with its `×`: Liska asks first, in case it was a slip of
the mouse. `ctrl+b` `2` goes to the second one.

### 🐾 Panes you can pick up

Every pane has a frame with its name, also when it is alone in its tab. Drag it
by that name. Drop it on an edge to dock it there, on the centre to swap, or on a
tab to move it over. The orange area shows where it will land.

![Dragging the shell pane: the lower half of the file manager is orange and says "dock below"](assets/move.png)

### 🐚 Any shell, side by side

PowerShell, Command Prompt, Git Bash, WSL, bash, zsh: Liska finds the shells you
have on the first start. Pick one for each new pane or tab.

### 🖧 Your servers, one key away

The servers of your `~/.ssh/config` are in the same list, as `web1 (ssh)`.
Liska reads only their names: your own `ssh` connects, with your keys, agent and
jump hosts, and Liska keeps no password. A pane on a server is named after it, also
when you type `ssh` yourself. When the connection drops, the pane stays and connects
again when you press enter; after a restart it waits for enter, so several servers
do not ask for passwords at once. From a script: `liska tab create --ssh web1`.

### 📂 Files, git, editing and reading, without leaving

| Tool | Start it | What for |
|---|---|---|
| Files | `ctrl+b` `f`, or `liska files` | Browse, copy, move, rename, delete; git colours |
| Git | `liska git` | As VS Code's Source Control: select several files, stage, unstage, discard, `.gitignore`, commit; push, pull, sync, branches, stash; `enter` shows a file's diff |
| Edit | `liska edit <file>` | Edit with syntax colours, or use your own `$EDITOR` |
| View | `liska view <file>` | Read markdown with tables, links and code |

![The git pane with an unstaged file and its diff](assets/git.png)

### 🔎 One key to find the rest

`ctrl+b` `a` opens the command palette: every action, with its shortcut.

![The command palette](assets/palette.png)

## Install

**Windows**, in PowerShell:

```powershell
irm https://liska-dev.github.io/install.ps1 | iex
```

**Linux and macOS**:

```bash
curl -fsSL https://liska-dev.github.io/install.sh | sh
```

or with [Homebrew](https://brew.sh): `brew install liska-dev/tap/liska`.

The commands need no administrator rights: they put `liska` and `liska-tools` in
your user folder and on your PATH, after checking them against the release's
checksums. Run the same command again to update; if Liska is running, the new
version starts after `liska server stop`. To remove Liska, add
`-Uninstall` on Windows (`& ([scriptblock]::Create((irm https://liska-dev.github.io/install.ps1))) -Uninstall`)
or `--uninstall` elsewhere (`curl -fsSL https://liska-dev.github.io/install.sh | sh -s -- --uninstall`);
your settings and sessions stay unless you add `-Purge` or `--purge`.

Or download from the [latest release](https://github.com/liska-dev/liska/releases/latest):

| System | File |
|---|---|
| Windows x64 | `liska-windows-x64.zip`: unpack it anywhere and run `liska.exe` |
| Linux x64, ARM64 | `liska-linux-x64.tar.gz`, `liska-linux-arm64.tar.gz`: they run on any distribution |
| Debian, Ubuntu | `liska_<version>_amd64.deb` or `_arm64.deb`: `sudo apt install ./liska_*.deb` |
| Fedora, openSUSE | `liska-<version>-1.x86_64.rpm` or `.aarch64.rpm`: `sudo dnf install ./liska-*.rpm` |
| macOS Apple Silicon, Intel | `liska-macos-arm64.tar.gz`, `liska-macos-x64.tar.gz` |

`SHA256SUMS` lists the checksum of every file. The files are not signed yet, so a
browser download gets a warning: Windows SmartScreen asks before it starts, and
macOS refuses a program from the internet until you allow it in System Settings,
Privacy & Security. The commands above and the packages do not have that problem.

### Code signing policy

The Windows files are **not signed yet**. Windows 11's Smart App Control blocks
unsigned programs: with it turned on, the file manager, git, editor and viewer do
not start ("could not start liska-tools.exe"). The Linux version inside WSL is not
affected, and is the way to use Liska there for now. Signing costs money or needs
a better-known project; we will sign as soon as one of the two is there.

- Every release file is built from this repository by
  [`release.yml`](.github/workflows/release.yml) on GitHub's own machines.
- Committer, reviewer and approver of releases: [rlegnain](https://github.com/rlegnain).
  Every change comes in by a pull request with tests.
- Privacy: Liska will not transfer any information to other networked systems
  unless specifically requested by the user or the person installing or operating it.

## Build from source

You need Rust (`rustup` picks the right version from `rust-toolchain.toml`) and
[Zig](https://ziglang.org/download/) 0.16.0. On Windows you also need the Visual
Studio Build Tools.

```bash
git clone https://github.com/liska-dev/liska.git && cd liska
cargo build --release                  # the multiplexer: target/release/liska
(cd tools && cargo build --release)    # the tools: tools/target/release/liska-tools
```

Put `liska` and `liska-tools` in the same folder, and run `liska`. On Windows, the
release zip also holds Microsoft's ConPTY, which Liska uses when it is there:
`python scripts/package_windows_conpty.py build-local` puts it beside your build.

## Keys

Press `ctrl+b`, let go, then:

| Key | Action |
|---|---|
| `a` | Command palette |
| `v`, `-` | Split to the right, split down |
| `shift+v`, `shift+c` | New pane, or new tab, with a shell of your choice |
| `h` `j` `k` `l` | Go to the pane on the left, below, above, on the right |
| `z`, `x` | Zoom the pane, close the pane |
| `c`, `n`, `p` | New tab, next tab, previous tab |
| `shift+x` | Close the tab, after a question |
| `shift+n` | New workspace |
| `f` | File manager beside this pane, in its folder |
| `1` to `9` | Go to that tab |
| `w` | Walk through workspaces, tabs and windows; `enter` goes there, `space` folds |
| `g` | List every workspace, tab and pane; `/` searches |
| `b` | The panel on the left: a narrow strip, and back |
| `r` | Resize panes |
| `[` | Select and copy with the keys |
| `s` | Settings and themes |
| `q` | Detach; everything keeps running |
| `?` | All keys, and what the circles mean |

`liska server stop` ends Liska and everything running in it. The next `liska`
brings your workspaces, tabs and windows back; `liska server stop --forget`
starts without them, and keeps a copy of the old layout.

Right-click a pane for its menu. Inside a tool, `?` without `ctrl+b` lists the
tool's own keys.

## Settings

The config file is `~/.config/liska/config.toml`, or `%APPDATA%\liska\config.toml`
on Windows. `liska --default-config` prints every option with an explanation.

```toml
[theme]
name = "liska"        # orange and black; "liska-light" is the fox on the snow

[ui]
pane_borders = "auto" # no frame around a pane that is alone in its tab

[tools]
editor = "nvim"       # open files here instead of in the built-in editor
```

There are 20 themes; `ctrl+b` `s` previews them. The light ones paint their own
background, so they work in a dark terminal too. `liska profiles detect` adds
shells you installed later.

## Status

Liska works on Linux (tested in WSL) and on Windows. What to know before you
try it:

- It has not had much daily use yet.
- Agent status is tested with a stand-in for Claude Code, on Linux. That is also
  the "claude" in the pictures. Real agents, and agents on Windows, still need
  testing.
- The tools start more slowly on Windows than on Linux: the git pane takes
  0.8 seconds with 200 changed files.
- macOS: CI builds it for Apple Silicon and Intel, but nobody has tried it on a
  Mac yet.
- Left out on purpose for now: floating panes, plugins, remote machines, use in
  a web browser, and force push from the git pane.

**Light** in numbers, measured with the downloads of 0.1.1 on 2026-12-21:

| | Linux | Windows |
|---|---|---|
| Cold start | 0.16 s | 0.32 s |
| Memory of Liska itself, with ten panes | 26 MB | 51 MB |
| Coming back to a session with ten panes | 0.02 s | 0.11 s |

The details, limits and open questions are in [SPEC.md](SPEC.md); known faults,
improvements and ideas for later in [future-feature.md](future-feature.md).

## Tests

```bash
cargo nextest run --locked             # the multiplexer
(cd tools && cargo test --locked)      # the tools
e2e/run.sh                             # in a browser terminal, with real keys and mouse
python3 scripts/smoke/tool_panes.py <liska> <liska-tools>    # end to end
```

GitHub runs them for every pull request and on `main`: the first two on Linux and
Windows, the browser and end-to-end tests on Linux. On macOS it only builds
(`.github/workflows/ci.yml`).

**To release a version:** set it in `Cargo.toml`, `tools/Cargo.toml` and both lock
files, add its section to `CHANGELOG.md`, and merge that. When `main` is green,
open Actions > Release > Run workflow and type the version; or push a tag like
`v0.1.2`. Either way `release.yml` builds, publishes, and updates Homebrew, with
`scripts/release.py`. A version like `0.1.2-rc.1` makes a trial release, which the
install commands skip.

The browser tests need Node and Python, and run on Linux. Under WSL, remove the
Windows folders from `PATH` first, or the multiplexer's tests time out.
`e2e/readme_pictures.py` takes the pictures on this page,
`e2e/tutorial_pictures.py` those in the tutorial, and `e2e/website_screens.py` the
screens that the website's demo is checked against.

## Thanks and licence

Liska stands on two projects, and would not exist without them:

- [herdr](https://github.com/ogulcancelik/herdr) (Apache-2.0): Liska is a fork
  of herdr 0.9.5. The multiplexer, its server and the agent detection come from
  there.
- [termide](https://github.com/termide/termide) (MIT): the tool panes are built
  on its panels.

They are not involved in Liska; please report Liska's problems here, not there.
[NOTICE](NOTICE) has the details.

Liska is licensed under the [Apache License 2.0](LICENSE).
