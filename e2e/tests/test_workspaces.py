"""Workspaces, worktrees, the navigator and the sidebar (SPEC 4)."""
import pytest

from liska_e2e import wait_until
from test_panes import palette


def names(s):
    return [w["label"] for w in s.workspaces()]


def active(s):
    return next(w["label"] for w in s.workspaces() if w["focused"])


@pytest.fixture
def two(t, s):
    """Workspaces proj and side; side is active."""
    t.prefix("shift+n")
    wait_until(lambda: len(names(s)) == 2, "a second workspace")
    t.settle()
    t.prefix("shift+w")
    t.wait_for("rename workspace")
    t.keys("ctrl+c")
    t.type("side")
    t.keys("enter")
    wait_until(lambda: names(s) == ["proj", "side"], lambda: names(s))
    t.wait_gone("rename workspace")


def test_new_and_renamed_workspace_is_in_the_sidebar(t, two):
    t.wait_for("side")
    assert t.at("side")[0] < 25


def test_click_in_the_sidebar_switches(t, s, two):
    t.click_text("proj")
    wait_until(lambda: active(s) == "proj", lambda: active(s))


def test_navigate_mode(t, s, two):
    t.prefix("w")
    t.wait_for("NAVIGATE")
    t.keys("up", "enter")
    wait_until(lambda: active(s) == "proj", lambda: active(s))
    t.wait_gone("NAVIGATE")


def test_previous_and_next(t, s, two):
    palette(t, "Previous workspace")
    wait_until(lambda: active(s) == "proj", lambda: active(s))
    palette(t, "Next workspace")
    wait_until(lambda: active(s) == "side", lambda: active(s))


def test_navigator_searches_and_opens(t, s, two):
    t.prefix("g")
    t.wait_for("go to")
    t.keys("/")
    t.type("proj")
    t.keys("enter")
    t.settle()
    if t.shows("go to"):  # the first Enter ends the search
        t.keys("enter")
    wait_until(lambda: active(s) == "proj", lambda: active(s))


def test_close_asks_first(t, s, two):
    t.prefix("shift+d")
    t.wait_for("Close workspace?")
    t.keys("esc")
    t.wait_gone("Close workspace?")
    assert names(s) == ["proj", "side"]


def test_close_confirmed(t, s, two):
    t.prefix("shift+d")
    t.wait_for("Close workspace?")
    t.keys("enter")
    wait_until(lambda: names(s) == ["proj"], lambda: names(s))


def test_cancelling_close_returns_to_navigate_mode(t, two):
    t.prefix("shift+d")
    t.wait_for("Close workspace?")
    t.keys("esc")
    t.wait_for("NAVIGATE")
    t.keys("esc")
    t.wait_gone("NAVIGATE")
    t.run("echo back-$((1))", shows="back-1")


def test_sidebar_hides_and_returns(t):
    t.prefix("b")
    t.wait_gone("spaces")
    t.prefix("b")
    t.wait_for("spaces")


def test_sidebar_can_be_hidden_completely(start):
    t = start(config='[ui]\nsidebar_collapsed_mode = "hidden"\n')
    t.prefix("b")
    t.wait_gone("spaces")
    wait_until(lambda: (found := t.find("╭─ bash ─")) and found[0][0] == 0, t.screen)


def test_worktree_create_open_and_delete(t, s):
    t.prefix("shift+g")
    t.wait_for("new worktree", "create and open")
    t.keys("enter")
    wait_until(lambda: len(s.workspaces()) == 2, t.screen)
    path = next(w["worktree"]["checkout_path"] for w in s.workspaces() if w["worktree"]["is_linked_worktree"])
    assert path in s.git("worktree", "list")
    t.settle()
    palette(t, "Delete worktree checkout")
    t.wait_for("esc cancel")
    t.keys("enter")
    wait_until(lambda: path not in s.git("worktree", "list"), t.screen)
    wait_until(lambda: len(s.workspaces()) == 1, t.screen)


def test_small_window_collapses_the_sidebar(t):
    t.resize(89, 30)
    t.wait_gone("spaces")
    t.prefix("b")
    t.wait_for("workspaces")
    t.prefix("b")
    t.wait_gone("spaces")
    t.resize(90, 30)  # still wide enough
    t.wait_for("workspaces")


def test_controls_below_the_cards(t, s):
    """"+ new" and "menu" stand below the cards; the menu sorts the agents."""
    t.click_text("+ new")
    wait_until(lambda: len(s.workspaces()) == 2, t.screen)
    t.click_text("menu")
    t.wait_for("reload config", "detach")
    t.click_text("sort agents by urgency")
    t.wait_gone("reload config")
    t.click_text("menu")
    t.wait_for("sort agents by place")


def test_cards_are_put_in_order_with_the_mouse(t, s, two):
    """A card is held by its frame or its name, and dropped between others."""
    before = names(s)
    t.settle()
    last, first = t.find(f" {before[-1]} ─")[0], t.find(f" {before[0]} ─")[0]
    t.drag((last[0] + 3, last[1]), (first[0] + 3, first[1] - 1), drop=False)
    t.wait_for("━" * 20)
    t.release()
    wait_until(lambda: names(s) == [before[-1], *before[:-1]], lambda: names(s))
    t.wait_gone("━" * 20)


def test_worktree_stands_under_its_repository_and_can_be_hidden(t, s):
    s.cli("worktree", "create", "--workspace", "w1", "--branch", "login", "--no-focus")
    t.wait_for("╭─ ▾ proj ─", "  ╭─ ▸ login ─")
    t.settle()
    t.click(*t.at("proj ─"), button="right")
    t.click_text("Hide worktrees")
    t.wait_for("╰─ +1 worktree ─")
    t.wait_gone("login")
    t.click_text("+1 worktree")
    t.wait_for("  ╭─ ▸ login ─")


@pytest.fixture
def den(t, s):
    """The first workspace with a tab without a name (one shell) and "build" (two); another one beside it."""
    s.cli("tab", "create", "--workspace", "w1", "--label", "build", "--no-focus")
    first = next(p["pane_id"] for p in s.panes() if p["pane_id"] != "w1:p1")
    below = s.cli("pane", "split", first, "--direction", "down", "--no-focus")["pane"]["pane_id"]
    s.cli("workspace", "create", "--label", "side", "--no-focus")
    other = next(p["pane_id"] for p in s.panes() if not p["pane_id"].startswith("w1:"))
    t.wait_for("╭─ ▾ proj ─", "│ build ", "│ ├ > bash", "│ └ > bash", "╭─ ▸ side ─", "│ 1 window ")
    t.settle()
    return first, below, other


def line(t, text, nth=0):
    """A cell in the middle of a line of the sidebar."""
    return t.find(text)[nth][0] + 5, t.find(text)[nth][1]


def test_tree_leads_to_every_window_with_one_click(t, s, den):
    first, below, other = den
    t.click(*line(t, "│ └ > bash", -1))
    wait_until(lambda: s.focused() == below, lambda: s.focused())
    t.settle()
    t.click(*line(t, "│ ├ > bash", -1))
    wait_until(lambda: s.focused() == first, lambda: s.focused())
    # Open the other card by hand, and go from it to its window.
    t.settle()
    t.click(*t.find("▸ side")[0])
    t.wait_for("▾ side", "▾ proj")
    t.settle()
    t.click(*line(t, "│ > bash", -1))
    wait_until(lambda: s.focused() == other, lambda: s.focused())
    t.wait_for("▸ proj")


def test_tree_opens_tabs_and_the_menus_of_windows(t, s, den):
    t.click(*line(t, "│ build", -1))
    wait_until(lambda: next(x for x in s.tabs() if x["label"] == "build")["focused"], lambda: s.tabs())
    t.settle()
    t.click(*line(t, "│ └ > bash", -1), button="right")
    t.wait_for("Split right", "Close pane")
    t.click_text("Close pane")
    wait_until(lambda: den[1] not in [p["pane_id"] for p in s.panes()], lambda: s.panes())


def test_windows_of_a_tab_without_a_name_are_held_together(t, s):
    """No line says which tab it is, and a number would not either."""
    s.cli("tab", "create", "--workspace", "w1", "--no-focus")
    t.wait_for("│ > bash                 │")
    t.prefix("v")
    s.wait_panes(3)
    t.wait_for("│ ┌ > bash               │", "│ └ > bash               │", "│ > bash                 │")
    assert not t.shows("│ 1 ") and not t.shows("│ 2 "), t.screen()


def test_tree_by_key(t, s, den):
    first, below, other = den
    t.prefix("w")
    t.wait_for("NAVIGATE")
    # proj, bash, build, bash, bash, side
    t.keys("down", "down", "down", "down", "enter")
    wait_until(lambda: s.focused() == below, lambda: s.focused())
    t.prefix("w")
    t.wait_for("NAVIGATE")
    t.keys("space")
    t.wait_for("▸ proj")
    t.keys("down", "enter")
    wait_until(lambda: active(s) == "side", lambda: active(s))


def test_cards_opened_by_hand_stay_open_after_a_restart(start, t, s, den):
    t.click(*t.find("▸ side")[0])
    t.wait_for("▾ side")
    t.prefix("q")
    wait_until(t.closed, "the window is closed")
    start(sandbox=s).wait_for("▾ proj", "▾ side")


def test_sidebar_has_the_frame_of_a_window(t, s, den):
    """Corners like the window beside it, and its words in the lines of the frame."""
    lines = t.lines()
    top, bottom = lines[0][:28], lines[-1][:28]
    assert top.startswith("╭─ workspaces ─") and top.endswith("─╮"), top
    assert bottom.startswith("╰─ + new ─") and bottom.endswith(" « ─╯"), bottom
    assert all(row[0] == "│" and row[27] == "│" for row in lines[1:-1]), t.screen()
    # Grey-brown like a window that is not active; orange while the keys go to it.
    quiet = t.cell(0, 0)["fg"]
    active = t.cell(*t.find("╭─ bash ─")[0])["fg"]
    assert quiet != active
    t.prefix("w")
    wait_until(lambda: t.cell(0, 0)["fg"] == active, lambda: t.cell(0, 0))
    t.keys("esc")
    wait_until(lambda: t.cell(0, 0)["fg"] == quiet, lambda: t.cell(0, 0))


def test_sidebar_is_made_wider_by_its_frame(t, den):
    t.drag((27, 12), (35, 12))
    wait_until(lambda: t.lines()[0][:36].endswith("╮") and t.lines()[12][35] == "│", t.screen)


def test_icons_tell_what_runs_in_each_window(t, s):
    s.cli("git", "--new-pane", s.project)
    s.cli("files", "--new-pane", s.project)
    s.wait_panes(3)
    t.wait_for("> bash", "± git", "≡ files")


def test_icons_can_be_switched_off(start):
    t = start(config='[ui]\nicons = "off"\n')
    t.sandbox.cli("git", "--new-pane", t.sandbox.project)
    t.wait_for("│ git ", "│ bash ")
    assert not t.shows("± git") and not t.shows("> bash"), t.screen()
