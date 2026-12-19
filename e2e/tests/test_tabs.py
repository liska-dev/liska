"""Tabs by key and by mouse (SPEC 4)."""
import pytest

from liska_e2e import wait_until
from test_panes import palette


def labels(s):
    return [tab["label"] for tab in s.tabs()]


def active(s):
    return next(tab["label"] for tab in s.tabs() if tab["focused"])


@pytest.fixture
def three(t, s):
    """Tabs 1, two and three; three is active."""
    for name in ("two", "three"):
        t.prefix("c")
        t.wait_for("new tab")
        t.keys("ctrl+c")  # clears the suggested name
        t.type(name)
        t.keys("enter")
        t.wait_gone("new tab")
        wait_until(lambda: name in labels(s), lambda: labels(s))
    t.settle()


def test_new_tabs_keep_their_names(s, three):
    assert labels(s) == ["1", "two", "three"] and active(s) == "three"


def test_switch_by_key(t, s, three):
    for key, name in (("1", "1"), ("2", "two"), ("n", "three"), ("p", "two")):
        t.prefix(key)
        wait_until(lambda: active(s) == name, f"prefix+{key} shows {name}")


def test_switch_by_click(t, s, three):
    t.click_text("two")
    wait_until(lambda: active(s) == "two", "click shows the tab")


def test_plus_button_opens_a_tab(t, s):
    t.click_text("+")
    t.wait_for("new tab")
    t.keys("enter")
    wait_until(lambda: len(s.tabs()) == 2, "a second tab")


def test_rename(t, s, three):
    t.prefix("shift+t")
    t.wait_for("rename tab")
    t.keys("ctrl+c")
    t.type("renamed")
    t.keys("enter")
    wait_until(lambda: active(s) == "renamed", lambda: labels(s))


def test_close(t, s, three):
    t.prefix("shift+x")
    wait_until(lambda: labels(s) == ["1", "two"], lambda: labels(s))


def test_drag_reorders(t, s, three):
    x, y = t.at("three")
    t.drag((x, y), (t.at(" 1 ")[0] - 1, y))
    wait_until(lambda: labels(s)[0] == "three", lambda: labels(s))


def test_move_by_action(t, s, three):
    palette(t, "Move tab left")
    wait_until(lambda: labels(s) == ["1", "three", "two"], lambda: labels(s))
    palette(t, "Move tab right")
    wait_until(lambda: labels(s) == ["1", "two", "three"], lambda: labels(s))


def test_context_menu_closes_the_clicked_tab(t, s, three):
    t.click_text("two", button="right")
    t.wait_for("New tab with profile")
    t.click_text("Close")
    wait_until(lambda: labels(s) == ["1", "three"], lambda: labels(s))
