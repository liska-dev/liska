#!/usr/bin/env python3
"""Take the pictures of the website's tutorial, each of the real Liska in a sandbox.

Usage: LISKA_BIN=... LISKA_TOOLS_BIN=... e2e/.venv/bin/python e2e/tutorial_pictures.py <website>/docs/pictures [scene ...]
Writes <scene>.png for every scene, or for those named. The project, the stand-in agent and the
finish are those of readme_pictures.py.
"""
import sys
import time
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
from playwright.sync_api import sync_playwright

from liska_e2e import Bridge, Terminal, wait_until
from readme_pictures import SCALE, demo, finish, other_workspace, report, start_agent

SCENES = {}


def scene(cols=112, rows=30, config="", first_run=False):
    def add(function):
        SCENES[function.__name__.replace("_", "-")] = (function, cols, rows, config, first_run)
        return function
    return add


def open_tool(t, s, tool, path, shows, zoom=False):
    before = {pane["pane_id"] for pane in s.panes()}
    s.cli(tool, "--new-pane", s.project / path)
    pane = wait_until(lambda: next((p["pane_id"] for p in s.panes() if p["pane_id"] not in before), None), f"{tool} opens")
    if zoom:
        s.cli("pane", "zoom", pane, "--on")
    t.wait_for(shows)
    t.settle(quiet=0.6)
    return pane


def menu_on(t, text, nth=0):
    x, y = t.find(text)[nth]
    t.click(x + 1, y, button="right")
    t.settle()


# Starting


@scene(first_run=True)
def welcome(t, s):
    t.wait_for("continue")


@scene(132, 34)
def the_screen(t, s):
    """Numbered, for the list below the picture."""
    t.run("git status --short", shows="?? ideas.md")
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    report(s, other_workspace(s, "attic"), "codex", "blocked", "sweep the attic too?")
    open_tool(t, s, "files", ".", "ideas.md")
    t.prefix("c")
    wait_until(lambda: len(s.tabs()) >= 4, "a tab")
    t.settle()
    t.prefix("1")
    t.settle(quiet=0.6)
    at = lambda text, dx=0, nth=0: (t.find(text)[nth][0] + dx, t.find(text)[nth][1])
    return [(13, 24), at("den ─", 6), at("attic", 8), at("+ new", 7), at("+", 3), (55, 18), at("~/den", 9), at("enter open", 44)]


# Panes


@scene()
def split(t, s):
    t.run("ls", shows="notes.md")
    t.prefix("v")
    s.wait_panes(2)
    t.settle()
    t.run("git log --oneline", shows="A den")
    t.prefix("-")
    s.wait_panes(3)
    t.settle()
    t.run("python3 test_den.py", shows="OK")


@scene(100, 28)
def pane_menu(t, s):
    t.prefix("v")
    s.wait_panes(2)
    t.settle()
    t.click(62, 6, button="right")
    t.wait_for("Zoom")


@scene(112, 24)
def resize_mode(t, s):
    t.prefix("v")
    s.wait_panes(2)
    t.prefix("r")
    t.wait_for("RESIZE")


@scene(116, 28)
def move_a_pane(t, s):
    t.run("python3 test_den.py", shows="OK")
    open_tool(t, s, "files", ".", "ideas.md")
    x, y = t.find("bash ─")[-1]
    left, top = t.find("~/den")[0]
    t.page.mouse.move(*t._pixel(x + 1, y))
    t.page.mouse.down()
    t.page.mouse.move(*t._pixel(x + 6, y + 4), steps=4)
    t.page.mouse.move(*t._pixel(left + 20, 24), steps=8)
    t.wait_for("dock below")


# Tabs


@scene(112, 22)
def tabs(t, s):
    open_tool(t, s, "files", ".", "ideas.md")
    for name in ("server", None):
        count = len(s.tabs())
        t.prefix("c")
        wait_until(lambda: len(s.tabs()) == count + 1, "a tab")
        t.settle()
        if name:
            t.prefix("shift+t")
            t.wait_for("rename tab")
            t.keys("ctrl+c")
            t.type(name)
            t.keys("enter")
            t.wait_gone("rename tab")
    t.settle()


@scene(112, 22)
def close_a_tab(t, s):
    t.prefix("c")
    wait_until(lambda: len(s.tabs()) == 2, "a tab")
    t.settle()
    t.run("python3 -m http.server 8123", shows="Serving")
    t.settle()
    t.prefix("shift+x")
    t.wait_for("Close tab?")


# Workspaces


@scene(104, 28)
def workspaces(t, s):
    t.prefix("shift+t")
    t.wait_for("rename tab")
    t.keys("ctrl+c")
    t.type("code")
    t.keys("enter")
    t.wait_gone("rename tab")
    t.prefix("v")
    s.wait_panes(2)
    start_agent(s, next(p["pane_id"] for p in s.panes() if p["pane_id"] != "w1:p1"))
    other_workspace(s, "burrow")
    report(s, other_workspace(s, "cellar"), "gemini", "idle")
    t.settle()
    t.click_text("▸", nth=0)
    t.settle()
    menu_on(t, "den ─")


@scene(104, 24)
def narrow_strip(t, s):
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    report(s, other_workspace(s, "attic"), "codex", "blocked")
    t.run("ls", shows="notes.md")
    t.prefix("b")
    t.wait_gone("+ new")


@scene(104, 26)
def navigate(t, s):
    other_workspace(s, "burrow")
    other_workspace(s, "attic")
    t.prefix("v")
    s.wait_panes(4)
    t.settle()
    t.prefix("w")
    t.wait_for("NAVIGATE")
    t.keys("down")


@scene(112, 30)
def navigator(t, s):
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    report(s, other_workspace(s, "attic"), "codex", "blocked")
    open_tool(t, s, "files", ".", "ideas.md")
    t.prefix("g")
    t.settle()


@scene(104, 26)
def new_worktree(t, s):
    t.prefix("shift+g")
    t.wait_for("checkout")


@scene(104, 26)
def worktrees(t, s):
    s.cli("worktree", "create", "--branch", "count-the-hens", "--trust-repository", "--no-focus")
    wait_until(lambda: len(s.workspaces()) == 2, "the worktree")
    pane = next(p["pane_id"] for p in s.panes() if p["pane_id"] != "w1:p1")
    start_agent(s, pane)
    t.run("git worktree list", shows="count-the-hens")


# Shells, text and the palette


@scene(100, 24)
def choose_a_shell(t, s):
    t.prefix("shift+v")
    t.wait_for("type to filter profiles")


# A stand-in for ssh: web1 answers with a shell of its own, db cannot be reached.
STAND_IN_SSH = r'''#!/bin/bash
host="${@: -1}"
if [ "$host" = db ]; then
  echo "ssh: connect to host db port 22: Connection timed out" >&2
  exit 255
fi
echo "Welcome to $host."
cd "$HOME/den" && PS1="deploy@$host:~/den\$ " exec bash --norc --noprofile -i
'''


@scene(112, 26)
def servers(t, s):
    (s.home / ".ssh").mkdir()
    (s.home / ".ssh/config").write_text("Host web1\n  User deploy\n\nHost db\n  User deploy\n")
    s.program("ssh", STAND_IN_SSH)
    t.prefix("shift+v")
    t.wait_for("web1 (ssh)")
    t.type("web1")
    t.keys("enter")
    s.wait_panes(2)
    t.wait_for("deploy@web1")
    t.settle()
    t.type("git log --oneline")
    t.keys("enter")
    t.wait_for("A den")
    web1 = next(p["pane_id"] for p in s.panes() if p["pane_id"] != "w1:p1")
    s.cli("pane", "split", web1, "--direction", "down", "--ssh", "db", "--focus")
    s.wait_panes(3)
    t.wait_for("not connected")


@scene(100, 26)
def copy_mode(t, s):
    t.run("cat den.py README.md", shows="See [notes]")
    t.prefix("[")
    t.wait_for("COPY")
    t.keys("/")
    t.type("item")
    t.keys("enter")
    t.settle()


@scene(104, 28)
def palette(t, s):
    t.prefix("a")
    t.wait_for("type to filter actions")
    t.type("split")
    t.settle()


@scene(104, 30)
def key_help(t, s):
    t.prefix("?")
    t.wait_for("prefix mode")


# Tools


@scene(118, 28)
def files(t, s):
    (s.project / "src").mkdir(exist_ok=True)
    (s.project / "src" / "hens.py").write_text("HENS = 7\n")
    open_tool(t, s, "files", ".", "ideas.md", zoom=True)
    for _ in range(3):
        t.keys("down")


@scene(112, 26)
def files_copy(t, s):
    open_tool(t, s, "files", ".", "ideas.md", zoom=True)
    t.click_text("notes.md")
    t.keys("f5")
    t.settle()


@scene(132, 30)
def files_open(t, s):
    open_tool(t, s, "files", ".", "ideas.md")
    s.cli("pane", "close", "w1:p1")
    t.settle()
    t.click_text("README.md")
    t.keys("f3")
    t.wait_for("to-do list for foxes")
    t.settle(quiet=0.6)


@scene(126, 26)
def git(t, s):
    open_tool(t, s, "git", ".", "─ Changes")
    s.cli("pane", "close", "w1:p1")
    t.settle()
    t.click_text("den.py")
    t.keys("s")
    t.wait_for("Staged Changes (1)")
    t.click_text("den.py")
    t.keys("enter")
    t.wait_for("text.strip()")
    t.settle(quiet=0.6)


@scene(112, 28)
def git_commit(t, s):
    open_tool(t, s, "git", ".", "─ Changes", zoom=True)
    x, y = t.find("[+] [×] ─")[0]
    t.click(x + 1, y)
    t.wait_for("Staged Changes (2)")
    t.settle()
    t.click_text("[c Commit]")
    t.settle()
    t.type("Trim what is added")


@scene(112, 24)
def git_select(t, s):
    """Several files chosen at once: the bar counts what each action takes."""
    open_tool(t, s, "git", ".", "─ Changes", zoom=True)
    for name in ("den.py", "ideas.md"):
        t.page.keyboard.down("Control")
        t.click_text(name)
        t.page.keyboard.up("Control")
    t.wait_for("2 selected")
    t.settle(quiet=0.6)


def with_remote(s):
    """den on a remote beside it, with one commit not pushed yet."""
    bare = s.root / "den-remote.git"
    s.git("init", "-q", "--bare", "-b", "main", str(bare))
    s.git("remote", "add", "origin", str(bare))
    s.git("push", "-q", "-u", "origin", "main")
    s.git("branch", "hen-house")
    s.git("add", "den.py")
    s.git("commit", "-qm", "Strip what is added")


@scene(112, 24)
def git_remote(t, s):
    with_remote(s)
    open_tool(t, s, "git", ".", "[Sync ↑1]", zoom=True)
    t.keys("p")
    t.wait_for("Push ↑")
    t.settle(quiet=0.6)


@scene(112, 24)
def git_branches(t, s):
    with_remote(s)
    open_tool(t, s, "git", ".", "[Sync ↑1]", zoom=True)
    t.keys("b")
    t.type("hen")
    t.wait_for("hen-house", "+ Create branch hen")
    t.settle(quiet=0.6)


@scene(112, 28)
def edit(t, s):
    open_tool(t, s, "edit", "den.py", "class Den", zoom=True)
    t.keys("ctrl+f")
    t.settle()
    t.type("items")
    t.keys("enter")


@scene(112, 26)
def unsaved(t, s):
    open_tool(t, s, "edit", "notes.md", "notes.md", zoom=True)
    t.type("Seven hens today. ")
    t.settle()
    t.keys("ctrl+q")
    t.settle()


@scene(104, 30)
def view(t, s):
    open_tool(t, s, "view", "README.md", "to-do list for foxes", zoom=True)


# Agents


@scene(116, 30)
def agents(t, s):
    start_agent(s, "w1:p1")
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    report(s, other_workspace(s, "attic"), "codex", "blocked", "sweep the attic too?")
    report(s, other_workspace(s, "cellar"), "gemini", "idle")
    t.settle()


@scene(116, 26, config='[ui.toast]\ndelivery = "liska"\ndelay_seconds = 0\n')
def notification(t, s):
    t.run("ls", shows="notes.md")
    pane = other_workspace(s, "attic")
    report(s, pane, "codex", "working")
    t.settle()
    report(s, pane, "codex", "blocked", "sweep the attic too?")
    t.wait_for("codex", "attic")
    time.sleep(0.6)


@scene(104, 30)
def integrations(t, s):
    t.prefix("s")
    t.wait_for("integrations")
    for _ in range(3):
        t.keys("tab")
        t.settle()


# Looks and settings


@scene(112, 30)
def themes(t, s):
    open_tool(t, s, "files", ".", "ideas.md")
    t.prefix("s")
    t.wait_for("liska-light")
    for _ in range(5):
        t.keys("down")
        t.settle()


@scene(118, 28, config='[theme]\nname = "liska-light"\n')
def liska_light(t, s):
    t.run("git status --short", shows="?? ideas.md")
    open_tool(t, s, "view", "README.md", "to-do list for foxes")


@scene(112, 28, config='[[keys.command]]\nkey = "prefix+alt+t"\ntype = "popup"\ncommand = "python3 test_den.py; read _"\nwidth = "60%"\nheight = "50%"\n\n[ui]\ntab_bar_right = [{ type = "text", text = "den" }, { type = "datetime", format = "%H:%M" }]\n')
def popup(t, s):
    t.run("ls", shows="notes.md")
    t.prefix("alt+t")
    t.wait_for("OK")


@scene(46, 24)
def phone(t, s):
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    t.run("ls", shows="notes.md")


@scene(46, 24)
def phone_switch(t, s):
    start_agent(s, other_workspace(s, "burrow"), finish=True)
    report(s, other_workspace(s, "attic"), "codex", "blocked")
    t.settle()
    t.click_text("switch")


def number(path, spots, cols, rows):
    """Put 1, 2, 3 on the picture, where the text names them."""
    picture = Image.open(path).convert("RGB")
    draw, font = ImageDraw.Draw(picture), ImageFont.load_default(size=13 * SCALE)
    for n, (x, y) in enumerate(spots, 1):
        cx, cy, r = (x + 0.5) * picture.width / cols, (y + 0.5) * picture.height / rows, 9 * SCALE
        draw.ellipse((cx - r, cy - r, cx + r, cy + r), fill="#f3ead8", outline="#181818", width=2 * SCALE)
        draw.text((cx, cy), str(n), fill="#181818", font=font, anchor="mm", stroke_width=1, stroke_fill="#181818")
    picture.save(path)


def take(name, folder):
    function, cols, rows, config, first_run = SCENES[name]
    path = Path(folder) / f"{name}.png"
    with sync_playwright() as p:
        browser, bridge = p.chromium.launch(), Bridge()
        sandbox = demo()
        if first_run:
            sandbox.config.unlink()
        elif config:
            sandbox.config.write_text(sandbox.config.read_text() + "\n" + config)
        try:
            t = Terminal(bridge, browser.new_context(device_scale_factor=SCALE), sandbox, cols=cols, rows=rows)
            if not first_run:
                t.wait_for("$ ")
                t.settle()
            spots = function(t, sandbox)
            t.settle(quiet=0.4)
            t.screenshot(path)
            if spots:
                number(path, spots, cols, rows)
            finish(path)
            return f"{path.name}: {path.stat().st_size // 1024} kB"
        except Exception as error:  # noqa: BLE001 - the others are still wanted
            return f"FAILED {name}: {str(error)[:400]}"
        finally:
            sandbox.close()
            browser.close()
            bridge.close()


if __name__ == "__main__":
    folder, names = sys.argv[1], sys.argv[2:] or list(SCENES)
    Path(folder).mkdir(parents=True, exist_ok=True)
    with ProcessPoolExecutor(6) as pool:
        done = list(pool.map(take, names, [folder] * len(names)))
    print("\n".join(done))
    sys.exit(any(line.startswith("FAILED") for line in done))
