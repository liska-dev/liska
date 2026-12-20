<p align="center">
  <img src="assets/banner.png" alt="Liska, Czech for fox: a light terminal for shells, agents and files" width="820">
</p>

**Liska** (from *liška*, Czech for fox 🦊) is a light terminal multiplexer. Every
window is a terminal pane, and a pane can run a shell, a coding agent, or one of
Liska's own tools: file manager, git status, editor and markdown viewer. Close
the terminal and everything keeps running; start `liska` again and it is all
still there.

**[Try a small version in your browser](https://liska-dev.github.io)** on Liska's website.

![Liska with a shell, an agent, the file manager and a rendered README side by side](assets/hero.png)

> **Status: early development.** There are no releases or installers yet; build
> it from source. [What works and what does not](#status) is below.

## What it does

### 🦊 Keeps an eye on your agents

Every workspace is a card in the sidebar, and every window with an agent has a
circle that says what it is doing: `●` needs you, `◐` working, `◉` done or `○`
idle. A card turns red when an agent in it needs you, and one click takes you
there. Liska recognises about twenty agent programs, among them Claude Code,
Codex, Gemini CLI, Copilot, Cursor and opencode.

### 🐚 Any shell, side by side

PowerShell, Command Prompt, Git Bash, WSL, bash, zsh: Liska finds the shells you
have on the first start. Pick one for each new pane or tab.

### 🌲 Every window, one click away

The card of the workspace you are in is a tree of its tabs and windows. Click a
line to go there, from wherever you are, or walk through them all with `ctrl+b`
`w`, the arrow keys and enter. The other cards stay folded until you open them.

### 🐾 Panes you can pick up

Drag a pane by the name in its frame. Drop it on an edge to dock it there, on
the centre to swap, or on a tab to move it over. The orange area shows where it
will land.

![Dragging the shell pane: the lower half of the file manager is orange and says "dock below"](assets/move.png)

### 📂 Files, git, editing and reading, without leaving

| Tool | Start it | What for |
|---|---|---|
| Files | `ctrl+b` `f`, or `liska files` | Browse, copy, move, rename, delete; git colours |
| Git | `liska git` | Stage, unstage, commit, and look at diffs |
| Edit | `liska edit <file>` | Edit with syntax colours, or use your own `$EDITOR` |
| View | `liska view <file>` | Read markdown with tables, links and code |

![The git pane with an unstaged file and its diff](assets/git.png)

### 🔎 One key to find the rest

`ctrl+b` `a` opens the command palette: every action, with its shortcut.

![The command palette](assets/palette.png)

## Build and run

You need Rust (`rustup` picks the right version from `rust-toolchain.toml`) and
[Zig](https://ziglang.org/download/) 0.16.0. On Windows you also need the Visual
Studio Build Tools.

```bash
git clone https://github.com/liska-dev/liska.git && cd liska
cargo build --release                  # the multiplexer: target/release/liska
(cd tools && cargo build --release)    # the tools: tools/target/release/liska-tools
```

Put `liska` and `liska-tools` in the same folder, and run `liska`.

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
| `f` | File manager in this pane's folder |
| `w` | Walk through workspaces, tabs and windows; `space` folds |
| `b` | Show or hide the sidebar |
| `s` | Settings and themes |
| `q` | Detach; everything keeps running |
| `?` | All keys |

Right-click a pane for its menu. Inside a tool, `?` without `ctrl+b` lists the
tool's own keys.

## Settings

The config file is `~/.config/liska/config.toml`, or `%APPDATA%\liska\config.toml`
on Windows. `liska --default-config` prints every option with an explanation.

```toml
[theme]
name = "liska"        # orange and black; "liska-light" is the fox on the snow

[tools]
editor = "nvim"       # open files here instead of in the built-in editor
```

There are 20 themes; `ctrl+b` `s` previews them. `liska profiles detect` adds
shells you installed later.

## Status

Liska works on Linux (tested in WSL) and on Windows. What to know before you
try it:

- It has not had much daily use yet.
- Agent status is tested with a stand-in for Claude Code, on Linux. That is also
  the "claude" in the pictures. Real agents, and agents on Windows, still need
  testing.
- The tools start more slowly on Windows than on Linux: the git pane takes
  almost a second with 200 changed files.
- macOS has never been built.
- Left out on purpose for now: floating panes, plugins, remote machines, use in
  a web browser, and git push and pull from the git pane.

**Light** in numbers, measured on 2026-12-18:

| | Linux | Windows |
|---|---|---|
| Cold start | 0.11 s | 0.34 s |
| Memory of Liska itself, with ten panes | 33 MB | 52 MB |
| Coming back to a session with ten panes | 0.02 s | 0.12 s |

The details, limits and open questions are in [SPEC.md](SPEC.md), and ideas for
later in [future-feature.md](future-feature.md).

## Tests

```bash
cargo nextest run --locked             # the multiplexer
(cd tools && cargo test --locked)      # the tools
e2e/run.sh                             # in a browser terminal, with real keys and mouse
python3 scripts/smoke/tool_panes.py <liska> <liska-tools>    # end to end
```

The browser tests need Node and Python, and run on Linux. Under WSL, remove the
Windows folders from `PATH` first, or the multiplexer's tests time out.
`e2e/readme_pictures.py` takes the pictures on this page.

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
