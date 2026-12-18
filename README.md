# Liska

Liska is a light terminal multiplexer in which every window is a terminal
pane. A pane can run a shell, an agent harness, or one of Liska's built-in
tools: file manager, git status, file editor, markdown viewer.

Status: early development. There are no releases, installers or packages
yet; build from source. See [SPEC.md](SPEC.md) for the design and the
milestones.

## Build

Requirements: Rust (the version in `rust-toolchain.toml` is installed
automatically by `rustup`), Zig 0.16.0, and on Windows the Visual Studio
Build Tools.

```bash
cargo build --release            # the multiplexer: target/release/liska
cd tools && cargo build --release  # the tool panes: liska-tools
```

Run `liska` to start or reattach. `ctrl+b q` detaches.

## Tests

```bash
cargo nextest run --locked
```

Tests start real servers. Under WSL, remove Windows folders from `PATH`
first, or lookups on `/mnt/c` make them time out.

## Origins and license

Liska is a hard fork of [herdr](https://github.com/ogulcancelik/herdr)
(Apache-2.0). Its tool panes are built on
[termide](https://github.com/termide/termide) (MIT). See `NOTICE`.

Liska is licensed under the [Apache License 2.0](LICENSE).
