# Future work

What could make Liska better: faults that are known, improvements, and ideas
from similar programs. Nothing here is decided; [SPEC.md](SPEC.md) says what
Liska does, and its section 11 what version 1 leaves out.

As of 0.1.3, 2026-12-27. The size is a guess: **S** is a day or less, **M**
some days, **L** weeks. Take an entry out when it is done;
`CHANGELOG.md` keeps it.

## Suggested next

1. Stage part of a file in the diff pane (M): the last of the git pane's four
   parts agreed on 2026-12-25.
2. A quick second `ctrl+click` that is lost (S): a fault, the fix is known.
3. Quick workspace keys (S): a fault, with a fix that already exists for tabs.
4. A faster start on Linux (S).
5. Show what an agent asks (M), and then the agent inbox (L).
6. Bring a forgotten layout back (S).

## Known faults

| What | Size |
|---|---|
| **"Next workspace" pressed twice quickly** moves one workspace, not two. Liska counts from the last state the server sent. Tabs had the same fault until 0.1.1; the fix is `asked_tab` in `src/client/shell`. "Next agent" is written the same way, but was not tried. | S |
| **On Windows Liska stops** when it opens a window and finds a file it does not know in its `conpty` folder. The install script no longer leaves one there, but anything else might. It should say so in the window and go on with Windows' own ConPTY. | S |
| **The git pane can say "0" for a moment** while it discards a staged file: it reads its two lists one after the other. The file itself is safe, and the lists are right again when the discard ends. | S |
| **On Windows, deleting a folder can block for good** while the file manager's background work still reads it: two threads then wait inside Windows and never come back. Seen only in the file manager's tests, where the test deletes its folder right after closing the tool (about 1 run in 8 on two cores); they now delete it on a thread of their own. Which background part it is, folder sizes or the folder watcher, is not known yet, nor whether deleting a folder in the file manager itself can freeze it. | M |
| **Windows 11's Smart App Control blocks the tools**, because the files are not signed: "could not start liska-tools.exe". SignPath Foundation, which signs open source for free, said no on 2026-12-22: the project is too little known, and may apply again later. Other ways: the Microsoft Store (free, signs an MSIX package; not tried), or a paid certificate. Signing needs a step in `release.yml` and a product name and version in the `.exe` files. | M |
| **A long error is cut off** at the right edge of its box, so the reason at its end cannot be read. It should wrap, and a blocked program should be named as that. | S |
| **The file manager offers what it cannot do.** Its help lists `p` for packing an archive, and "go to a folder" speaks of `sftp://`; Liska has neither. And of an archive it shows only the names: a file in it can be neither opened nor copied out. Hide what is missing, or add it. | S |
| **Two quick `ctrl+click`s in a pane can lose the second.** Liska first asks the server whether a `ctrl+click` is on a link, naming the version of the pane's text it was made on. When the first click changes the pane before the second question arrives (the git pane marks a file and draws again), the server answers "stale content", and the click is dropped instead of passed on to the program (`PaneLinkActivate` in `src/client/shell/actions.rs`). Seen in a browser test on GitHub's slow Linux machine on 2026-12-25; the test now waits between clicks. Fix: pass the click on then too, and only skip opening a web address. | S |
| **Tests on Windows fail now and then on the developer's computer**: git gets "Permission denied" writing its own files in `%TEMP%`, in a different test each time, about 1 run in 3, `main` as well (2026-12-26). Most likely Windows Defender looking at the new files; GitHub's Windows machine passes. The tests could make their repositories somewhere else, or try again. | S |
| **The integrations list in the settings is too narrow** by a few characters: the button reads "instal", and "antigravity" runs into "not found". | S |

## Improvements

### Faster

| What | Size |
|---|---|
| **Start on Linux.** The download needs 0.16 s, a build made on the same computer 0.06 s. Liska looks only every 50 ms whether its server is ready (`SOCKET_POLL_INTERVAL` in `src/server/autodetect.rs`), and the difference is just two such waits: looking more often should win most of it back. Not tried. | S |
| **The git pane on Windows** takes 0.8 s with 200 changed files, on Linux 0.04 s. | M |

### Agents

| What | Size |
|---|---|
| **Show what an agent asks.** The card of an agent that needs you has room for a line of text, but none of Liska's own integrations fills it. | M |
| **Agent inbox**, as tuios and Zellij have it: one list of every agent that waits, answered without going there. | L |
| **Try real agents**, on Linux and on Windows. So far their states are tested with a stand-in. | M |

### Git

| What | Size |
|---|---|
| **Stage part of a file** (agreed on 2026-12-25, next): hunks and lines in the diff pane, from the stage mode of termide's diff panel, which Liska shows read-only today (`diff.rs`): `space` a hunk, `V` lines, `D` discard, `U` unstage, `[` and `]` to the next or last hunk. The diff follows the git pane's cursor. | M |
| **Delete, rename and merge branches** (later). | M |
| **The diff of all changed files at once**, in one pane; today `enter` shows one file's. | M |
| **A pane with the graph of commits and branches**, as VS Code's Source Control Graph: every branch as a line, with branch and tag names, and a click on a commit shows its files and their diffs. termide has such a panel, `panel-git-log`, with a graph drawn in box characters and a branch picker. It is in `tools/vendor/termide`, but `liska-tools` does not use it yet, and the git pane says that the commit log is not there. It could be a fifth tool, opened like the other four. | M |

### Everyday use

| What | Size |
|---|---|
| **Bring a layout back.** `liska server stop --forget` keeps a copy in `session-backups`, and older ones are in `session-snapshots`, but no command opens them again. | S |
| **Start fresh from the menu** and the command palette, not only by command. | S |
| **Say that a new version is there**, with a link to what is new. Installing it stays with the user: no self-updater. | S |
| **Remote folders in the file manager**: SFTP, perhaps also FTP, SMB and NFS, as termide has them. Liska switched them off on purpose (`SPEC.md`, 6.2): they bring about 120 more libraries, among them SSH and TLS, and a store for passwords, so Liska would hold passwords and server keys. Turning termide's feature on again is the small part; checking server keys, keeping passwords safe and testing on Windows is the work. Until then: `ssh` in a pane, `sshfs` on Linux, or a shared folder as `\\server\share` on Windows (not tried). | M |
| **Floating panes**, as tuios and Zellij have them. | L |
| **Use in a web browser**, as tuios and Zellij have it. | L |
| **Ask before closing a pane.** `ctrl+b` `x` and "Close pane" in the pane's menu close it at once; Liska asks only when it is the last pane of the workspace (`request_pane_close` in `src/client/shell/overlay_input.rs`). A tab always asks. A pane should ask too, at least when something runs in it: an agent, a program other than a shell that waits, or a file with unsaved changes. `ui.confirm_close` turns the question off, as for tabs. | S |
| **Buttons that open a pane**, as VS Code's activity bar: a row of icons at the left of the panel or at its bottom, one each for a terminal, the file manager, git, a server (ssh), and the commit graph once it exists. Today these are `ctrl+b` keys, the command palette and the right-click menu. They could be the same as the icons beside the windows in the sidebar. | M |
| **A layout for a new workspace**: a terminal on the left and the file manager on the right, both in the workspace's folder, instead of one shell. A setting chooses it, and one shell stays possible. A first step to the named layout files of `SPEC.md`, section 10. | S |

### Ideas from VS Code

Other things VS Code has that could suit Liska. None is decided; LSP, the debugger and extensions stay left out (`SPEC.md`, section 11).

| What | Size |
|---|---|
| **Open a file by its name** (`ctrl+p` in VS Code): type part of a name, pick from the files of the folder, and it opens in the editor. | M |
| **Search in all files** (`ctrl+shift+f`): a pane listing every place a text appears in the folder; `enter` opens the file at that line. It could use `rg` when that is installed. | M |
| **Several files in one editor pane**, with a tab for each, and a list of files opened lately. | M |
| **Diffs side by side**, besides the one column the diff pane has now. | M |
| **Blame and a file's history**: who changed a line last, and the commits of one file (VS Code's Timeline). termide has the blame part (`git/src/blame.rs`). | M |
| **Merge conflicts in the editor**: both sides shown, take one, the other or both. | L |
| **Markdown beside its source**: the viewer next to the editor, following its place while one types. | M |
| **Drag a file from the file manager onto a terminal** to type its path there. | S |
| **Change keys in a list**, as VS Code's Keyboard Shortcuts: every key with its action, searchable, and a new key written to `[keys]` in the config file. | M |

### Installing

| What | Size |
|---|---|
| **Show how far a download is.** It took from 8 to 40 seconds here, and the install commands only say "Downloading". | S |
| **winget and Scoop** for Windows. | S |
| **AUR, and package sources** for apt and dnf, so that the system updates Liska. | M |
| **Signed files**, so that Windows and macOS do not warn about a browser download. Certificates cost money every year. | M |
| **Windows on ARM.** | M |
| **Try it on a Mac and on Linux with ARM.** Both are built, and nobody has run them yet. Then the website and the README can stop saying "untested". | S |

## Comparison with similar programs

Checked on 2026-12-19, Liska's own column again with 0.1.3:
[tuios](https://github.com/Gaurav-Gosain/tuios) 0.13.3,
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
| **Git changes** | Stage, commit, amend, discard, diff, push, pull, branches, stash; several files at once | Stage, diff, agent review | None found | Stage, commit, log, stash, branches | Diff, patch, merge |
| **Git worktrees** | Yes | Yes | None found | Yes | Yes, its main purpose |
| **Markdown view** | Yes | Yes | None found | Yes | No |
| **Command palette** | Yes | Yes | None found | Yes | In its dashboard |
| **Floating panes** | No | Yes | Yes | None found | Through tmux |
| **Use in a web browser** | No | Yes | Yes | None found | No |
| **Other machines** | No | Yes, over SSH | Yes, web client | Files only | Yes, over SSH |
| **Plugins** | No | Yes | Yes | Yes | None found |
| **Themes** | 20 | 345 | About 40 | 44 | Not checked |
| **GitHub stars** | Public since December 2026 | 7,008 | 36,722 | 201 | 3,127 |
