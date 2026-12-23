# Changes

What changed in each release of Liska, newest first. A release's page on GitHub
shows its section from here.

## 0.1.2

- **Your servers in the list of shells.** Every `Host` in `~/.ssh/config` (on
  Windows `%USERPROFILE%\.ssh\config`) is there as `web1 (ssh)`. Liska reads only
  the names: your own `ssh` connects, with your keys, agent and jump hosts, and
  Liska keeps no password. `[ssh] hosts = false` leaves them out.
- **A pane on a server is named after it**, also when you type `ssh web1`
  yourself. The file manager and git say that they show this computer, not the
  server.
- **A lost connection waits for you.** The pane stays, says so, and connects again
  when you press enter; nothing retries by itself. After a restart, panes on
  servers wait for enter, so that they do not all ask for a password at once.
  Meanwhile the panel says "not connected".
- **From scripts:** `liska tab create --ssh web1`, and `--ssh` for `pane split` and
  `workspace create`.
- **Fixed: two terminals on one pane.** When two terminals showed the same pane,
  one of them could miss new text until something else changed.

To update, run the install command again, or `brew upgrade liska`. If Liska was
running, the new version starts after `liska server stop`.

## 0.1.1

- **Start without your old windows:** `liska server stop --forget` stops Liska, and
  the next start begins with one empty window. A copy of the old layout is kept,
  and your settings stay. Plain `liska server stop` still brings everything back.
- **Fixed: old tools after an update.** Windows from the last session ran the file
  manager, git, editor and viewer of an older Liska in another folder, as long as
  that copy was still there. They now use the tools of the Liska you start.
- **Fixed: "next tab" pressed quickly** after another tab shortcut could end on the
  wrong tab.

To update, run the install command again, or `brew upgrade liska`. If Liska was
running, the new version starts after `liska server stop`.

## 0.1.0

The first release. Liska started as a fork of herdr 0.9.5; this is what it adds.

- **Downloads for Windows, Linux and macOS**, and one command to install:
  `irm https://liska-dev.github.io/install.ps1 | iex` in PowerShell,
  `curl -fsSL https://liska-dev.github.io/install.sh | sh` in Linux and macOS,
  `brew install liska-dev/tap/liska` with Homebrew. There are `.deb` and `.rpm`
  packages too. macOS is untested so far.
- **Workspaces are cards** in the panel on the left. The one you are in is a tree
  of its windows; the others show their agents and fold away.
- **A circle shows what each agent does**: `●` needs you, `◐` working, `◉` done
  and not looked at yet, `○` idle. The top of the panel counts who needs you.
- **Tabs name themselves** after what runs in them, stand in one row, and ask
  before they close. A double click renames one.
- **Every window has a frame with its name.** Drag it by the name to dock it at
  an edge, swap it, or move it to another tab.
- **Tools of its own**: a file manager, git, an editor and a markdown viewer.
- **Any shell side by side**: PowerShell, Command Prompt, Git Bash, WSL, bash and
  zsh are found on the first start.
- **20 themes**, among them Liska's own: orange and black, and the fox on the snow.
