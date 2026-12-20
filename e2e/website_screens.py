#!/usr/bin/env python3
"""Screens of the real Liska that the website's playable demo is held against.

Usage: LISKA_BIN=... LISKA_TOOLS_BIN=... e2e/.venv/bin/python e2e/website_screens.py <website>/tests/liska-screens.json.gz

Every screen is the demo's scene: den with bash, claude, files and view; burrow with an
idle codex in three windows; attic with one. Each cell keeps its text, colours, boldness and
underline. The split ratios come from Liska's saved session, so that the demo can lay the
windows out the same way. Re-run it when Liska's look changes.
"""
import glob
import gzip
import json
import sys
import time
from concurrent.futures import ProcessPoolExecutor

from playwright.sync_api import sync_playwright

from liska_e2e import Bridge, Terminal
from readme_pictures import demo, other_workspace, report

# theme, columns, rows, and whether to take every state or only the first
SCREENS = [("liska", 120, 30, True), ("liska-light", 120, 30, True), ("liska", 134, 30, False), ("liska", 88, 30, False), ("liska", 60, 30, False)]


def cells(t):
    return t.page.evaluate("""([cols, rows]) => {
        const out = [];
        for (let y = 0; y < rows; y++) {
            const row = [];
            for (let x = 0; x < cols; x++) {
                const c = liska.cell(x, y);
                row.push([c.text || " ", c.fg, c.bg, c.bold ? 1 : 0, c.underline ? 1 : 0]);
            }
            out.push(row);
        }
        return out;
    }""", [t.cols, t.rows])


def compact(grid):
    """A row as its text and runs of [length, foreground, background, bold, underline]."""
    rows = []
    for row in grid:
        runs = []
        for _, *style in row:
            if runs and runs[-1][1:] == style:
                runs[-1][0] += 1
            else:
                runs.append([1, *style])
        rows.append(["".join(c[0] for c in row), runs])
    return rows


def ratios(s):
    """The split ratios of the first tab, from the saved session, in the order of the tree."""
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        for path in glob.glob(f"{s.home}/.config/**/session.json", recursive=True):
            session = json.loads(open(path).read())
            found = []

            def walk(node):
                split = node.get("Split") if isinstance(node, dict) else None
                if split:
                    found.append(split["ratio"])
                    walk(split["first"])
                    walk(split["second"])
                elif isinstance(node, dict):
                    for value in node.values():
                        if isinstance(value, (dict, list)):
                            walk(value)
                elif isinstance(node, list):
                    for value in node[:1]:
                        walk(value)

            walk(session)
            if len(found) >= 3:
                return found[:3]
        time.sleep(.3)
    raise AssertionError("no saved session")


def take(job):
    theme, cols, rows, every = job
    with sync_playwright() as p:
        browser, bridge = p.chromium.launch(), Bridge()
        s = demo()
        s.config.write_text(s.config.read_text() + f'\n[theme]\nname = "{theme}"\n')
        try:
            t = Terminal(bridge, browser.new_context(), s, cols=cols, rows=rows)
            t.wait_for("$ ")
            t.run("git status --short", shows="?? ideas.md")
            t.run("python3 test_den.py", shows="OK")
            burrow = other_workspace(s, "burrow")
            report(s, burrow, "codex", "idle")
            for _ in range(2):
                s.cli("pane", "split", burrow, "--direction", "down", "--no-focus")
            other_workspace(s, "attic")
            s.cli("view", "--new-pane", s.project / "README.md")
            t.wait_for("foxes")
            s.cli("files", "--new-pane", "--from-pane", "w1:p1", s.project)
            t.wait_for("ideas.md")
            claude = s.cli("pane", "split", "w1:p1", "--direction", "down", "--no-focus")["pane"]["pane_id"]
            report(s, claude, "claude", "working")
            t.wait_gone("(git)")
            t.settle(quiet=1)
            rects = s.rects()
            left = cols - max(r["x"] + r["width"] for r in rects.values())
            top = 1 if cols > 64 else 2
            view = max(rects.values(), key=lambda r: r["x"])
            files = next(r for k, r in rects.items() if k not in ("w1:p1", claude) and r is not view)
            # A tool hears where the keyboard is only from a click, not when a window
            # opens; a click on its header bar moves nothing else.
            for r in (view, files):
                t.click(left + r["x"] + 3, top + r["y"] + 1)
                t.settle(quiet=.6)
            t.settle(quiet=1)
            shots = {"start": cells(t)}
            if every:
                for state, name in (("blocked", "asks"), ("idle", "idle"), ("working", None)):
                    report(s, claude, "claude", state)
                    t.settle(quiet=1)
                    if name:
                        shots[name] = cells(t)
                t.click(*t.find("▾ den")[0])
                t.settle(quiet=1)
                shots["folded"] = cells(t)
                t.click(*t.find("▸ den")[0])
                bash = rects["w1:p1"]
                t.click(left + bash["x"] + bash["width"] // 2, top + bash["y"] + bash["height"] // 2)
                t.settle(quiet=1)
                shots["bash"] = cells(t)
                title = t.find("╭─ bash ─")[0]
                for name, down in (("dock_below", .9), ("swap", .5)):
                    to = (left + view["x"] + view["width"] // 2, top + view["y"] + int(view["height"] * down))
                    t.drag((title[0] + 3, title[1]), to, drop=False)
                    t.settle(quiet=1)
                    shots[name] = cells(t)
                    t.keys("esc")
                    t.release()
                    t.settle(quiet=1)
            screen = {"ratios": ratios(s), "claude": rects[claude], "left": left, "top": top, "view": view,
                      "shots": {name: compact(grid) for name, grid in shots.items()}}
            return f"{theme}-{cols}x{rows}", screen
        finally:
            s.close()
            browser.close()
            bridge.close()


if __name__ == "__main__":
    with ProcessPoolExecutor(len(SCREENS)) as pool:
        screens = dict(pool.map(take, SCREENS))
    with gzip.open(sys.argv[1], "wt") as out:
        json.dump(screens, out, separators=(",", ":"))
    for name, screen in screens.items():
        print(name, ", ".join(screen["shots"]), screen["ratios"])
