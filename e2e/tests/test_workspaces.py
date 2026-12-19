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
    wait_until(lambda: (found := t.find("$")) and found[0][0] == 0, t.screen)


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
    t.resize(90, 30)
    t.wait_gone("spaces")
    t.prefix("b")
    t.wait_for("workspaces")
    t.prefix("b")
    t.wait_gone("spaces")
    t.resize(130, 30)
    t.wait_for("workspaces")


def test_controls_in_the_frames_of_the_cards(t, s):
    """"+ new" and "menu" are written into the frame of the workspaces card."""
    t.click_text("+ new")
    wait_until(lambda: len(s.workspaces()) == 2, t.screen)
    t.click_text("menu")
    t.wait_for("reload config", "detach")
    t.keys("esc")
    t.wait_gone("reload config")
    t.click_text("grouped")
    t.wait_for("priority")
