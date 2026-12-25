"""The viewer and the editor (SPEC 6.2, 6.3)."""
import fcntl
import os
import pty
import re
import select
import signal
import struct
import termios
import time
from concurrent.futures import ThreadPoolExecutor

import pytest

from liska_e2e import find_binary, wait_until

TOOLS = find_binary("liska-tools", "LISKA_TOOLS_BIN")


@pytest.fixture
def tool(t, s):
    """tool("edit", "src/main.rs", "println") opens a tool pane, focuses it and waits for text."""
    def open_tool(name, path, shows):
        s.cli(name, "--new-pane", "--from-pane", "w1:p1", s.project / path)
        t.wait_for(shows)
        if s.focused() == "w1:p1":
            t.prefix("l")
        t.prefix("z")
        t.wait_for("Z ×")
        t.settle()
        return s.focused()
    return open_tool


def test_markdown_is_rendered(t, s, tool):
    s.write("rich.md", "# Title\n\n| a | b |\n|---|---|\n| one | two |\n\n```rust\nfn x() {}\n```\n\n- [x] done\n")
    tool("view", "rich.md", "Title")
    t.wait_for("one", "two", "fn x()")
    assert not t.shows("```") and not t.shows("|---|")
    x, y = t.find("fn x()")[0]
    assert t.cell(x, y)["fg"] != t.cell(x + 3, y)["fg"], "the code is not highlighted"


def test_link_opens_in_the_same_pane(t, s, tool):
    tool("view", "README.md", "other page")
    t.click(*t.find("other page")[0])
    t.wait_for("Reached by a link.")
    assert len(s.panes()) == 2


def test_link_is_clickable_along_its_whole_length(t, tool):
    tool("view", "README.md", "other page")
    x, y = t.find("other page")[0]
    t.click(x + len("other"), y)
    t.wait_for("Reached by a link.")


def test_view_reloads_when_the_file_changes(t, s, tool):
    tool("view", "README.md", "Sample Heading")
    s.write("README.md", "# Changed Heading\n")
    t.wait_for("Changed Heading")


def test_view_scrolls_and_searches(t, s, tool):
    s.write("long.md", "\n\n".join(f"line number {n}" for n in range(1, 200)))
    tool("view", "long.md", "line number 1")
    t.wheel(60, 20, 5)
    t.wait_gone("line number 1\n")
    t.keys("ctrl+f")
    t.wait_for("Find")
    t.type("number 150")
    t.keys("enter")
    t.wait_for("line number 150")


def test_edit_save_and_undo(t, s, tool):
    tool("edit", "src/main.rs", "println")
    t.type("// top ")
    t.wait_for("// top fn main", "main.rs*")
    assert s.read("src/main.rs").startswith("fn main")
    t.keys("ctrl+s")
    wait_until(lambda: s.read("src/main.rs").startswith("// top fn main"), t.screen)
    t.wait_gone("main.rs*")
    t.keys("ctrl+z")
    t.wait_gone("// top")


def test_click_places_the_cursor(t, tool):
    tool("edit", "src/main.rs", "println")
    t.click(*t.find("println")[0])
    t.type("@")
    t.wait_for("@println")


def test_editor_highlights_and_searches(t, tool):
    tool("edit", "src/main.rs", "println")
    x, y = t.find("fn main")[0]
    assert t.cell(x, y)["fg"] != t.cell(x + 3, y)["fg"], "the code is not highlighted"
    t.keys("ctrl+f")
    t.wait_for("Find")
    t.type("hi")
    t.wait_for("1 of 1")


def test_quit_with_unsaved_changes_asks(t, s, tool):
    tool("edit", "src/main.rs", "println")
    t.type("ZZ")
    t.wait_for("ZZfn main")
    t.keys("ctrl+q")
    t.wait_for("Save changes before closing?")
    t.keys("esc")
    t.wait_gone("Save changes before closing?")
    assert len(s.panes()) == 2
    t.keys("ctrl+q")
    t.wait_for("Save changes before closing?")
    t.click_text("[ Discard ]")
    s.wait_panes(1)
    assert "ZZ" not in s.read("src/main.rs")


def test_unsaved_changes_are_never_replaced(t, s):
    s.cli("files", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("docs.md")
    manager = ({p["pane_id"] for p in s.panes()} - {"w1:p1"}).pop()
    s.cli("open", "--from-pane", manager, s.project / "src/main.rs")
    t.wait_for("println")
    editor = ({p["pane_id"] for p in s.panes()} - {"w1:p1", manager}).pop()
    t.click(*t.at("println"))
    t.type("ZZ")
    t.wait_for("main.rs*")
    # The editor reports its state through the command line, so ask until the rule is in force.
    wait_until(lambda: "ZZ" in s.text(editor), "the typed text")
    t.settle(quiet=0.5)
    s.cli("open", "--from-pane", manager, s.project / "docs.md")
    wait_until(lambda: len(s.tabs()) == 2, t.screen)
    assert "ZZ" in s.text(editor) and "ZZ" not in s.read("src/main.rs")


def test_external_editor_from_the_config(start):
    t = start(config='[tools]\neditor = "myedit"\n')
    s = t.sandbox
    s.program("myedit", '#!/bin/sh\necho "external editor: $1"\nsleep 300\n')
    s.cli("files", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("docs.md")
    manager = ({p["pane_id"] for p in s.panes()} - {"w1:p1"}).pop()
    s.cli("open", "--from-pane", manager, s.project / "docs.md")
    t.wait_for("external editor:")


def test_a_crashing_tool_closes_only_its_pane(t, s, tool):
    import os
    import signal

    tool("view", "README.md", "Sample Heading")
    crashed = [p for p in s.processes() if b"liska-tools" in open(f"/proc/{p}/cmdline", "rb").read()]
    assert len(crashed) == 1
    os.kill(crashed[0], signal.SIGKILL)
    s.wait_panes(1)
    t.wait_gone("Sample Heading")
    t.settle()
    t.run("echo alive-$((1))", shows="alive-1")


def test_one_frame_that_dims_without_the_keyboard(t, s):
    s.cli("view", "--new-pane", "--from-pane", "w1:p1", s.project / "README.md")
    t.wait_for("Sample Heading")
    t.settle()
    # The title row sits right under the pane's own frame.
    x, y = t.find("~/proj/README.md")[0]
    assert t.lines()[y][x - 2] == "│" and "─" not in t.lines()[y][x - 2:]
    with_keyboard = t.cell(x, y)
    t.prefix("h")
    wait_until(lambda: (now := t.cell(x, y))["fg"] != with_keyboard["fg"] and now["bg"] != with_keyboard["bg"], "the title dims")
    t.prefix("l")
    wait_until(lambda: t.cell(x, y) == with_keyboard, "the title is bright again")


@pytest.mark.parametrize("name,path,key", [("files", ".", "?"), ("git", ".", "?"), ("view", "README.md", "?"), ("edit", "src/main.rs", "f1")])
def test_help_lists_the_keys(t, s, tool, name, path, key):
    s.write("docs.md", "changed\n")
    tool(name, path, {"files": "docs.md", "git": "─ Changes", "view": "Sample", "edit": "println"}[name])
    t.keys(key)
    t.wait_for("keys", "quit")
    t.keys("esc")
    t.wait_gone("╭ keys")


def fills(size, later, delay, folder):
    """Start the viewer in a terminal `size` wide and make it `later` wide
    after `delay` seconds. Does it draw itself as wide as that?"""
    pid, fd = pty.fork()
    if pid == 0:
        os.environ.update(TERM="xterm-256color", HOME=str(folder))
        for name in ("LISKA_PANE_ID", "LISKA_BIN_PATH", "LISKA_CONFIG_PATH"):
            os.environ.pop(name, None)
        os.execv(TOOLS, [TOOLS, "view", str(folder / "a.txt")])
    try:
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 12, size, 0, 0))
        time.sleep(delay)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 12, later, 0, 0))
        out, end = b"", time.time() + 2
        while time.time() < end:
            if select.select([fd], [], [], 0.1)[0]:
                out += os.read(fd, 65536)
            if re.search(f"─{{{size + 1},}}", out.decode(errors="replace")):
                return True
        return False
    finally:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        os.close(fd)


def test_a_tool_notices_that_its_pane_grew_while_it_started(tmp_path):
    (tmp_path / "a.txt").write_text("text\n")
    delays = [n / 20000 for n in range(800)]  # up to 40 ms: it starts in about 25
    with ThreadPoolExecutor(8) as pool:
        filled = list(pool.map(lambda delay: fills(40, 100, delay, tmp_path), delays))
    missed = [f"{delay * 1000:g} ms" for delay, good in zip(delays, filled) if not good]
    assert not missed, f"still narrow when it grew after {missed}"
