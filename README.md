# Liska

Liska is a light terminal multiplexer in which every window is a terminal
pane. A pane can run a shell, an agent harness, or one of Liska's built-in
tools: file manager, git status, file editor, markdown viewer.

Status: early development. There are no releases, installers or packages
yet; build from source. See [SPEC.md](SPEC.md) for the design, what is done
and what is open.

## Build

Requirements: Rust (the version in `rust-toolchain.toml` is installed
automatically by `rustup`), Zig 0.16.0, and on Windows the Visual Studio
Build Tools.

```bash
cargo build --release            # the multiplexer: target/release/liska
cd tools && cargo build --release  # the tool panes: liska-tools
```

Keep `liska` and `liska-tools` in the same folder. Run `liska` to start or
reattach.

## Use

Every key below follows the prefix, `ctrl+b`.

| Key | Action |
|---|---|
| `a` | Command palette: every action, with its key |
| `f` | File manager in the focused pane's folder |
| `shift+v`, `shift+c` | New pane, or new tab, with a shell profile |
| `b` | Show or hide the sidebar (hidden by itself in small windows) |
| `?` | All keys; inside a tool pane, `?` without the prefix lists its keys |
| `q` | Detach; everything keeps running |

- **Tools** also start from the right-click menu and from any shell:
  `liska files`, `liska git`, `liska edit <file>`, `liska view <file>`.
- **Move a pane** by dragging its name in the frame, or with Alt and the left button
  anywhere on it. Drop on an edge to dock, on the centre to swap, on a tab to
  move it there.
- **Colours:** the theme is `liska`; `ctrl+b` `s` previews and picks another.
- **Shell profiles** are detected on first start and written to the config
  file. `liska profiles detect` adds shells installed later.
- **Editor:** files open in `[tools] editor`, `$VISUAL`, `$EDITOR`, or the
  built-in editor, in that order.

## Tests

```bash
cargo nextest run --locked                 # the core
cd tools && cargo test --locked            # the tools
python3 scripts/smoke/tool_panes.py <liska> <liska-tools>   # end to end
e2e/run.sh                                 # in a browser terminal: keys, mouse, pictures
```

The browser tests need Node and Python, and run on Linux. In Claude Code, the
`liska-tester` agent runs them and tries features by hand.

Tests start real servers. Under WSL, remove Windows folders from `PATH`
first, or lookups on `/mnt/c` make them time out.

## Origins and license

Liska is a hard fork of [herdr](https://github.com/ogulcancelik/herdr)
(Apache-2.0). Its tool panes are built on
[termide](https://github.com/termide/termide) (MIT). See `NOTICE`.

Liska is licensed under the [Apache License 2.0](LICENSE).
