# liska


<p align="center">
  <img src="assets/logo.png" alt="liska" width="100" />
</p>

<p align="center">
  <a href="https://liska.dev">liska.dev</a> · <a href="#install">install</a> · <a href="https://liska.dev/docs/quick-start/">quick start</a> · <a href="https://liska.dev/docs/">docs</a>
</p>

<p align="center">
  English · <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-666666?labelColor=333333" alt="Apache 2.0 license" /></a>
  <a href="https://github.com/liskadev/liska/releases"><img src="https://img.shields.io/github/downloads/liskadev/liska/total?labelColor=333333&color=666666" alt="total GitHub release downloads" /></a>
  <a href="https://github.com/liskadev/liska/stargazers"><img src="https://img.shields.io/github/stars/liskadev/liska?labelColor=333333&color=666666&logo=github" alt="GitHub stars" /></a>
  <a href="https://github.com/liskadev/liska/releases/latest"><img src="https://img.shields.io/github/v/release/liskadev/liska?label=release&labelColor=333333&color=666666" alt="latest stable release" /></a>
  <a href="https://formulae.brew.sh/formula/liska"><img src="https://img.shields.io/homebrew/v/liska?label=homebrew&labelColor=333333&color=666666" alt="Homebrew version" /></a>
  <a href="https://x.com/liskadev"><img src="https://img.shields.io/badge/follow-%40liskadev-000000?logo=x&logoColor=white" alt="follow @liskadev on X" /></a>
</p>

---

https://github.com/user-attachments/assets/043ec09f-4bdd-41d5-aee0-8fda6b83e267

**the runtime your coding agents live on.**

- **detach without stopping work** — liska keeps terminals running in a background server when you close the client or lose your SSH connection. after a server or machine restart, liska restores the saved layout and can resume supported agent sessions; the original processes do not survive. [session state →](https://liska.dev/docs/session-state/)
- **several machines, one window** — keep local work and saved ssh machines together, with a combined agent list and independent reconnects. [remote machines →](https://liska.dev/docs/connecting-machines/)
- **never hunt for the stuck one** — every pane is marked working, blocked, or idle. when an agent stops and needs an answer, liska says so.
- **agent-native** — agents drive liska through the cli and socket api: they can spawn panes, prompt each other, and wait until another agent is genuinely blocked. [agent skill →](https://liska.dev/docs/agent-skill/)
- **runs what you already run** — claude code, codex, cursor, opencode, grok and the rest. liska doesn't wrap or replace them; it owns their terminals. building an agent? [add liska support →](https://liska.dev/docs/add-liska-support/)
- **keyboard and mouse, both first-class** — tmux-style prefix keys *and* click, drag, split. pick per moment, not per tool.
- **plugins** — extend panes and workflows. [browse the marketplace →](https://liska.dev/plugins/)
- **one rust binary, no electron** — runs in whatever terminal you already use.

---

## install

```bash
curl -fsSL https://liska.dev/install.sh | sh
```

or `brew install liska` · `mise use -g liska` · windows: `powershell -ExecutionPolicy Bypass -c "irm https://liska.dev/install.ps1 | iex"` · [endpoint-protected Windows](https://liska.dev/docs/windows-beta/) · [binaries](https://github.com/liskadev/liska/releases)

then start it where the work lives:

```bash
liska
```

run your agents, split panes, walk away. `ctrl+b q` detaches, `liska` reattaches. [quick start →](https://liska.dev/docs/quick-start/)

## docs

everything lives at [liska.dev/docs](https://liska.dev/docs/): [quick start](https://liska.dev/docs/quick-start/) · [concepts](https://liska.dev/docs/concepts/) · [supported agents](https://liska.dev/docs/agents/) · [keyboard](https://liska.dev/docs/keyboard/) · [configuration](https://liska.dev/docs/configuration/) · [session state](https://liska.dev/docs/session-state/) · [connecting machines](https://liska.dev/docs/connecting-machines/) · [remote](https://liska.dev/docs/persistence-remote/) · [integrations](https://liska.dev/docs/integrations/) · [add liska support to your agent](https://liska.dev/docs/add-liska-support/) · [plugins](https://liska.dev/docs/plugins/) · [socket api](https://liska.dev/docs/socket-api/)

## thanks

every past sponsor and backer is listed in [SPONSORS.md](./SPONSORS.md) — thank you 🐑

enterprise / partnership: hey@liska.dev

## agent instructions

if you are an ai agent helping with this repository, read [`AGENTS.md`](./AGENTS.md) before making changes and read [`CONTRIBUTING.md`](./CONTRIBUTING.md) before opening issues or PRs.

## development

```bash
git clone https://github.com/liskadev/liska
cd liska
cargo build --release

just test        # unit tests
just check       # formatting, tests, and maintenance checks
```

## license

Liska is licensed under the [Apache License 2.0](LICENSE).
