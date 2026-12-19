---
name: liska-e2e
description: Test Liska in a real terminal with real keys, mouse and screenshots, using Playwright. Use when asked to test Liska, check a feature or a change end to end, reproduce a UI bug, look at what Liska draws, or add or fix browser tests in e2e/.
---

# Testing Liska in a browser

Playwright only drives web pages, so `e2e/` runs Liska on a pseudo-terminal and
shows it in xterm.js on a local page. Playwright types, clicks, drags and takes
pictures there. Every run gets its own temporary home, config, server and
sample git project. The user's own Liska is never touched: do not run `liska`
directly for a test, always go through the two commands below.

## Two commands

**The test suite**, about 30 seconds:

```sh
e2e/run.sh                      # everything
e2e/run.sh -k drag              # by name
e2e/run.sh tests/test_git.py    # one file
e2e/run.sh --headed -n 0        # watch it
```

After a failure, `e2e/results/<test>/` holds a picture, the screen as text and
Liska's logs. Look at the picture before deciding what went wrong.

**A live Liska** to try things by hand, one step per command. Each step waits
for the screen to settle and prints it:

```sh
e2e/drive.py start [--config FILE] [--first-run] [--cols 120 --rows 35]
e2e/drive.py keys ctrl+b shift+v        # keys in turn, Liska's spelling
e2e/drive.py type 'echo hi'
e2e/drive.py click 'Split right'        # or a cell: click 60 10 --button right
e2e/drive.py drag 40 10 100 10 --hold alt   # --no-drop, then `drop`
e2e/drive.py wait 'README.md'           # or --gone
e2e/drive.py shot /tmp/liska.png        # then read the picture
e2e/drive.py cli pane list              # the same server's command line
e2e/drive.py sh 'git status --short'    # a shell in the sample project
e2e/drive.py stop                       # always, when done
```

`--name x` before the command runs several side by side. `--help` lists the rest.

Both use the newest build they find: `target/`, `tools/target/`,
`$CARGO_TARGET_DIR` or `../liska-build/linux/`. `drive.py info` shows which.
After changing Rust code, build first, or set `LISKA_BIN` and `LISKA_TOOLS_BIN`.

## How to test a feature

1. Read what it should do in `SPEC.md`, and its row in
   [features.md](features.md), which lists every feature and what covers it.
2. Run the tests that cover it.
3. Try it live, including what the tests leave out: odd sizes, long names,
   cancelling halfway, doing it twice, mouse instead of keys.
4. Check the result twice: on the screen, and in the real state (`cli pane
   list`, the file on disk, `git status`). A screen can look right while the
   state is wrong.
5. Reproduce any problem from a fresh `start` before calling it a bug. Check
   that the code or its tests do not intend it.

## Writing a test

Put it in the file for its feature. `t` is the terminal, `s` its sandbox;
`start(config=...)` makes one with other settings.

```python
def test_split_right(t, s):
    t.prefix("v")
    s.wait_panes(2)
    t.run("echo made-$((40+2))", shows="made-42")
```

- Wait for a result (`wait_for`, `wait_gone`, `wait_until`, `s.wait_panes`),
  never for a fixed time. Wait for the result on screen before the next key:
  a tool drops keys while it works.
- Make a command's output differ from its text, as `$((40+2))` does, or the
  typed line already matches.
- `t.find(text)` gives cells, `t.spot(pane, across, down)` a point in a pane,
  `t.cell(x, y)` the colours and style there.
- A confirmed Liska bug gets a test of the right behaviour with
  `@pytest.mark.xfail(strict=True, reason="BUG: ...")`. It fails once the bug
  is fixed; remove the mark then. Never loosen a test to make it pass.
- A new palette action must be added to `ACTIONS` in `tests/test_palette.py`
  and to features.md.
- Run a new test several times; eight run at once, so timing varies.

## Traps

- Liska holds a lone Esc for 150 ms. The library waits that out; raw Playwright
  calls do not.
- Esc on "Close workspace?" goes to Navigate mode on purpose.
- Every framed pane has a name in its top line (`bash`, `files`), so a word like
  `bash` or `claude` can be on screen more than once.
- This is Linux only. `scripts/smoke/tool_panes.py` checks Windows builds.
- Speed is not measured here; `scripts/smoke/measure.py` does that, on its own.
