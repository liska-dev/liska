# Future features

How Liska compares with similar programs, as a source of ideas. Nothing here
is decided; [SPEC.md](SPEC.md) says what Liska does, and its section 11 what
version 1 leaves out.

## Comparison

Checked on 2026-12-19: [tuios](https://github.com/Gaurav-Gosain/tuios) 0.13.3,
[Zellij](https://github.com/zellij-org/zellij) 0.46.1,
[termide](https://github.com/termide/termide) 0.52.2 and
[workmux](https://github.com/raine/workmux) 0.1.289. Taken from their
documentation and source; none of the four was run. "None found" means a search
showed nothing, so the feature could still exist.

| Feature | Liska | tuios | Zellij | termide | workmux |
|---|---|---|---|---|---|
| **What it is** | Multiplexer with tools | Multiplexer for agents | General multiplexer | Editor and workspace | Worktree manager on top of tmux, Zellij, etc. |
| **Runs on Windows** | Yes | Yes | Yes | Yes | No Windows download |
| **Keeps running when closed** | Yes | Yes | Yes | Not on Windows | Through tmux |
| **Drag tiled panes by mouse** | Yes | Yes | Floating panes only | Yes | None of its own |
| **Pick a shell per pane** | Yes, from a list | None found | By command | Yes, from a list | By config |
| **Status of Claude, Codex, etc.** | Yes | Yes, plus an inbox to answer them | Yes, an inbox | None found | Yes, plus a dashboard |
| **Built-in AI agent** | No | No | No | Yes | No |
| **File manager** | Yes | File list and preview | File browser | Yes, including remote files | No |
| **Built-in editor** | Yes | Opens yours | Opens yours | Yes, with code completion and a debugger | Opens yours |
| **Git changes** | Stage, commit, diff | Stage, diff, agent review | None found | Stage, commit, log, stash, branches | Diff, patch, merge |
| **Git worktrees** | Yes | Yes | None found | Yes | Yes, its main purpose |
| **Markdown view** | Yes | Yes | None found | Yes | No |
| **Command palette** | Yes | Yes | None found | Yes | In its dashboard |
| **Floating panes** | No | Yes | Yes | None found | Through tmux |
| **Use in a web browser** | No | Yes | Yes | None found | No |
| **Other machines** | No | Yes, over SSH | Yes, web client | Files only | Yes, over SSH |
| **Plugins** | No | Yes | Yes | Yes | None found |
| **Themes** | 20 | 345 | About 40 | 44 | Not checked |
| **GitHub stars** | Not published | 7,008 | 36,722 | 201 | 3,127 |

## Ideas from it

1. **Agent inbox** (tuios, Zellij): one list of every agent that waits for an
   answer, answered without switching panes. Liska already detects when an
   agent needs the user. Suggested first.
2. **Floating panes** (tuios, Zellij).
3. **Use in a web browser** (tuios, Zellij).
