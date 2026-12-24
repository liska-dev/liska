#!/usr/bin/env python3
"""Take the README's pictures of Liska, in a sandbox with a small demo project.

Usage: LISKA_BIN=... LISKA_TOOLS_BIN=... e2e/.venv/bin/python e2e/readme_pictures.py [scene ...]
Writes assets/<scene>.png. The agent in them is e2e/stand_in_agent.py.
"""
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw
from playwright.sync_api import sync_playwright

from liska_e2e import Bridge, Sandbox, Terminal, wait_until

HERE = Path(__file__).parent
ASSETS = HERE.parent / "assets"
SCALE = 2

README = """# Den

A to-do list for foxes, **in one file**.

| Command | Does |
|---|---|
| `add` | Remember something |
| `done` | Forget it again |

```python
den.add("count the hens")
den.done(1)
```

- No cloud
- No account
- See [notes](notes.md)
"""
DEN = '''"""A to-do list for foxes."""


class Den:
    def __init__(self):
        self.items = []

    def add(self, text):
        self.items.append(text)
        return len(self.items)

    def done(self, number):
        return self.items.pop(number - 1)
'''
TEST = '''import unittest

from den import Den


class DenTest(unittest.TestCase):
    def test_add(self):
        self.assertEqual(Den().add("hens"), 1)

    def test_done(self):
        den = Den()
        den.add("hens")
        self.assertEqual(den.done(1), "hens")


if __name__ == "__main__":
    unittest.main()
'''


def demo():
    """A sandbox whose project is a small, real Python program in ~/den."""
    s = Sandbox(env={"PYTHONDONTWRITEBYTECODE": "1"})
    s.project = s.project.rename(s.home / "den")
    s.git("rm", "-rq", "docs.md", "src")
    s.write("README.md", README)
    s.write("den.py", DEN)
    s.git("add", "-A")
    s.git("commit", "-qm", "A den to keep things in", "--amend")
    s.write("test_den.py", TEST)
    s.write("notes.md", "# Notes\n\nHens sleep at nine.\n")
    s.git("add", "-A")
    s.git("commit", "-qm", "Test adding and finishing")
    s.write("den.py", DEN.replace("        self.items.append(text)\n", "        self.items.append(text.strip())\n")
            .replace("        return self.items.pop(number - 1)\n", "        \"\"\"Forget item `number`, counted from 1.\"\"\"\n        return self.items.pop(number - 1)\n"))
    s.write("ideas.md", "# Ideas\n\n- a second door\n")
    s.program("claude", (HERE / "stand_in_agent.py").read_text())
    return s


def agents(s):
    return {a["pane_id"]: a["agent_status"] for a in s.cli("agent", "list")["agents"]}


def start_agent(s, pane, finish=False):
    s.cli("pane", "run", pane, "claude")
    wait_until(lambda: agents(s).get(pane) == "working", lambda: agents(s), 20)
    if finish:
        s.cli("pane", "send-keys", pane, "enter")
        wait_until(lambda: agents(s).get(pane) in ("done", "idle"), lambda: agents(s), 20)


def other_workspace(s, name):
    folder = s.home / name
    folder.mkdir()
    made = s.cli("workspace", "create", "--cwd", folder, "--label", name, "--no-focus")
    return next(p["pane_id"] for p in s.panes() if p["workspace_id"] == made["workspace"]["workspace_id"])


def report(s, pane, agent, state, title=None):
    s.cli("pane", "report-agent", pane, "--source", "demo", "--agent", agent, "--state", state)
    if title:
        s.cli("pane", "report-metadata", pane, "--source", "demo", "--title", title)


def hero(t, s):
    t.run("git log --format=%s", shows="Test adding")
    t.run("git status --short", shows="?? ideas.md")
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    asks = other_workspace(s, "attic")
    report(s, asks, "codex", "blocked", "sweep the attic too?")
    s.cli("view", "--new-pane", s.project / "README.md")
    s.wait_panes(4)  # with one in each of the other workspaces
    t.wait_for("to-do list for foxes")
    s.cli("files", "--new-pane", "--from-pane", "w1:p1", s.project)
    s.wait_panes(5)
    t.wait_for("ideas.md")
    below = s.cli("pane", "split", "w1:p1", "--direction", "down", "--no-focus")["pane"]["pane_id"]
    files = next(p["pane_id"] for p in s.panes() if p["focused"] and p["workspace_id"] == "w1")
    for pane in (files, "w1:p1"):
        s.cli("pane", "resize", "--pane", pane, "--direction", "right", "--amount", "0.08")
    start_agent(s, below)
    t.wait_gone("(git)")  # the file manager has read the git state


def tree(t, s):
    """Two tabs, four workspaces, and an agent in each state."""
    s.cli("tab", "rename", "w1:t1", "code")
    t.run("python3 test_den.py", shows="OK")
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    report(s, other_workspace(s, "attic"), "codex", "blocked", "sweep the attic too?")
    cellar = other_workspace(s, "cellar")
    report(s, cellar, "gemini", "idle")
    s.cli("pane", "split", cellar, "--direction", "down", "--no-focus")
    s.cli("tab", "create", "--workspace", "w1", "--label", "docs", "--no-focus")
    shell = next(p["pane_id"] for p in s.panes() if p["workspace_id"] == "w1" and p["tab_id"] != "w1:t1")
    s.cli("files", "--new-pane", "--from-pane", shell, s.project)
    s.cli("view", "--new-pane", "--from-pane", shell, s.project / "README.md")
    s.cli("pane", "close", shell)
    claude = s.cli("pane", "split", "w1:p1", "--direction", "right", "--focus")["pane"]["pane_id"]
    start_agent(s, claude)
    t.wait_for("├ ¶ view", "└ ≡ files")


def git(t, s):
    s.cli("git", "--new-pane")
    t.wait_for("[Stage all]")
    t.click_text("den.py")
    t.keys("enter")
    s.wait_panes(3)
    s.cli("pane", "close", "w1:p1")
    s.wait_panes(2)
    s.cli("pane", "resize", "--pane", "w1:p2", "--direction", "left", "--amount", "0.1")
    t.wait_for("text.strip()")


def palette(t, s):
    t.run("python3 test_den.py", shows="OK")
    t.prefix("v")
    s.wait_panes(2)
    t.prefix("a")
    t.wait_for("command palette")


def move(t, s):
    t.run("python3 test_den.py", shows="OK")
    s.cli("files", "--new-pane", s.project)
    t.wait_for("ideas.md")
    s.cli("view", "--new-pane", s.project / "README.md")
    s.wait_panes(3)
    t.wait_for("to-do list for foxes")
    t.settle()
    t.wait_gone("(git)")
    t.drag(t.at("╭─ bash ─"), t.spot("w1:p2", 0.5, 0.95), drop=False)
    t.wait_for("dock below")


SCENES = {"hero": (hero, 140, 36), "tree": (tree, 104, 28), "git": (git, 126, 26), "palette": (palette, 104, 28), "move": (move, 116, 28)}


def finish(path):
    """Black margin, round corners, and few enough colours for a small file."""
    shot, edge = Image.open(path).convert("RGB"), 10 * SCALE
    page = Image.new("RGB", (shot.width + 2 * edge, shot.height + 2 * edge), "black")
    page.paste(shot, (edge, edge))
    # The 64 colours that cover most stay as they are. The others, mostly edges of
    # letters, share 191: each counts by the root of what it covers, so that a
    # small green circle stays green. The last is for outside the corners.
    seen = sorted(page.getcolors(page.width * page.height), reverse=True)
    rest = [color for count, color in seen[64:] for _ in range(round(count ** 0.5))] or [(0, 0, 0)]
    edges = Image.new("RGB", (len(rest), 1))
    edges.putdata(rest)
    edges = edges.quantize(191, method=Image.Quantize.MEDIANCUT).getpalette()[:3 * 191]
    colors = [color for _, color in seen[:64]] + list(zip(*[iter(edges)] * 3))
    nearest = {}
    for number, (_, color) in enumerate(seen):
        distance = lambda other: sum((a - b) ** 2 for a, b in zip(color, colors[other]))
        nearest[color] = number if number < 64 else min(range(len(colors)), key=distance)
    cells = [nearest[color] for color in page.getdata()]
    page = Image.new("P", page.size)
    page.putdata(cells)
    table = [value for color in colors for value in color]
    page.putpalette(table + [0] * (3 * 256 - len(table)))
    outside = Image.new("L", page.size, 255)
    ImageDraw.Draw(outside).rounded_rectangle((0, 0, page.width - 1, page.height - 1), 24 * SCALE, fill=0)
    page.paste(255, mask=outside)
    page.save(path, transparency=255)  # optimize would renumber the colours


def take(name):
    scene, cols, rows = SCENES[name]
    path = ASSETS / f"{name}.png"
    with sync_playwright() as p:
        browser, bridge, sandbox = p.chromium.launch(), Bridge(), demo()
        try:
            t = Terminal(bridge, browser.new_context(device_scale_factor=SCALE), sandbox, cols=cols, rows=rows)
            t.wait_for("$ ")
            scene(t, sandbox)
            t.settle(quiet=0.6)
            t.screenshot(path)
            screen = t.screen()
        finally:
            sandbox.close()
            browser.close()
            bridge.close()
    finish(path)
    return f"{path.name}: {path.stat().st_size // 1024} kB", screen


if __name__ == "__main__":
    with ProcessPoolExecutor() as pool:
        for line, _ in pool.map(take, sys.argv[1:] or SCENES):
            print(line)
