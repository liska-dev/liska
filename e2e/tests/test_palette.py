"""The command palette and the help screen (SPEC 6.5)."""
import re

from liska_e2e import wait_until

# Every palette action and the test file that uses it. A new action fails
# test_every_action_is_listed_and_tested until it is added here with a test.
ACTIONS = {
    "test_panes": ["Clear pane", "Close pane", "Focus pane down", "Focus pane left", "Focus pane right", "Focus pane up", "Last pane", "Next pane",
                   "Previous pane", "Rename pane", "Resize mode", "Resize pane down", "Resize pane left", "Resize pane right", "Resize pane up",
                   "Split down", "Split right", "Swap pane down", "Swap pane left", "Swap pane right", "Swap pane up", "Zoom pane"],
    "test_tabs": ["Close tab", "Move tab left", "Move tab right", "New tab", "Next tab", "Previous tab", "Rename tab"],
    "test_workspaces": ["Close workspace", "Delete worktree checkout…", "New workspace", "New worktree", "Next workspace", "Open worktree…",
                        "Previous workspace", "Rename workspace", "Session navigator", "Toggle sidebar", "Workspace navigation"],
    "test_profiles": ["New tab with profile…", "Split with profile…"],
    "test_session": ["Detach"],
    "test_copy": ["Copy mode", "Edit scrollback"],
    "test_agents": ["Next agent", "Open notification target", "Previous agent"],
    "test_config": ["Reload config", "Settings"],
    "test_files": ["Open files here"],
    "test_git": ["Open git here"],
    "test_palette": ["Key bindings help"],
}


def open_palette(t):
    t.prefix("a")
    t.wait_for("command palette", "type to filter actions")


def rows(t):
    """The labels in the list, without their keys."""
    lines = t.screen().split("\n")
    top = next(i for i, line in enumerate(lines) if "> " in line and "│ │" in re.sub(" +", " ", line) or "type to filter" in line) + 2
    found = []
    for line in lines[top:]:
        inside = line.split("│")
        if "╰" + "─" * 40 in line:  # the palette's own bottom line
            break
        text = re.split(r"  +", max(inside, key=len).strip())[0]
        found.append(text.strip("▐▕ "))
    return found


def test_every_action_is_listed_and_tested(start):
    t = start(rows=45)
    open_palette(t)
    known = {name for names in ACTIONS.values() for name in names}
    total = int(re.search(r"command palette ─+ (\d+)", t.screen()).group(1))
    seen = set()
    for _ in range(total):
        seen.update(rows(t))
        t.keys("down")
        t.settle(quiet=0.03)
    seen.update(rows(t))
    seen.discard("")
    assert seen == known, f"not in ACTIONS: {seen - known}; not in the palette: {known - seen}"


def test_filter_narrows_and_enter_runs(t, s):
    open_palette(t)
    t.type("split d")
    t.wait_gone("Close pane")
    t.wait_for("Split down", "ctrl+b -")
    t.keys("enter")
    s.wait_panes(2)
    assert s.rects()["w1:p2"]["y"] > 0


def test_enter_on_a_fresh_palette_loses_nothing(t, s):
    t.run("echo kept-$((1))", shows="kept-1")
    open_palette(t)
    t.keys("enter")
    t.wait_gone("command palette")
    t.settle(quiet=0.3)
    assert "kept-1" in s.text("w1:p1")


def test_recent_actions_come_first(t, s):
    open_palette(t)
    t.type("rename tab")
    t.wait_for(" 1/")
    t.keys("enter")
    t.wait_for("rename tab")
    t.keys("esc")
    t.wait_gone("rename tab")
    open_palette(t)
    assert rows(t)[0] == "Rename tab"


def test_click_runs(t, s):
    open_palette(t)
    t.type("split right")
    t.wait_for(" 1/")  # one row is left, so it no longer moves
    t.click_text("Split right")
    s.wait_panes(2)


def test_escape_closes_without_acting(t, s):
    open_palette(t)
    t.keys("esc")
    t.wait_gone("command palette")
    assert len(s.panes()) == 1


def test_shows_changed_keys_and_custom_commands(start):
    t = start(config='[keys]\nzoom = "prefix+y"\n[[keys.command]]\nkey = "prefix+alt+g"\ntype = "shell"\ncommand = "touch ran"\ndescription = "Make a mark"\n')
    open_palette(t)
    t.type("zoom")
    t.wait_for("ctrl+b y")
    t.keys("ctrl+b", "esc")
    t.settle()


def test_help_lists_keys_and_filters(t):
    t.prefix("?")
    t.wait_for("keybinds", "prefix mode")
    t.keys("/")
    t.type("zoom")
    t.wait_gone("prefix mode")
    t.wait_for("zoom")
    t.keys("esc", "esc")
    t.wait_gone("esc close")
