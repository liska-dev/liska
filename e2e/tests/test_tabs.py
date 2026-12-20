"""Tabs by key and by mouse (SPEC 4, 6.8)."""
import time

import pytest

from liska_e2e import wait_until
from test_panes import palette


def labels(s):
    return [tab["label"] for tab in s.tabs()]


def active(s):
    return next(tab["label"] for tab in s.tabs() if tab["focused"])


def rename(t, name):
    """Give the open tab a name; without one it goes back to naming itself."""
    t.prefix("shift+t")
    t.wait_for("rename tab")
    t.keys("ctrl+c")
    t.type(name)
    t.keys("enter")
    t.wait_gone("rename tab")


def confirm(t, *shows):
    """Answer the question that comes before a tab closes."""
    t.wait_for("Close tab?", *shows)
    t.keys("enter")
    t.wait_gone("Close tab?")


def new_tab(t):
    count = len(t.sandbox.tabs())
    t.prefix("c")
    wait_until(lambda: len(t.sandbox.tabs()) == count + 1, lambda: t.sandbox.tabs())
    t.settle()


def bar(t):
    """The row with the names of the tabs, right of the sidebar."""
    return t.lines()[1][28:].rstrip()


@pytest.fixture
def three(t, s):
    """Tabs 1, two and three; three is active."""
    for name in ("two", "three"):
        new_tab(t)
        rename(t, name)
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
    t.click(*t.at(" + "))
    wait_until(lambda: len(s.tabs()) == 2, "a second tab")
    assert not t.shows("new tab"), "it opens without a question"


def test_a_setting_brings_the_question_back(start):
    t = start(config="[ui]\nprompt_new_tab_name = true\n")
    t.prefix("c")
    t.wait_for("new tab")
    t.type("notes")
    t.keys("enter")
    wait_until(lambda: labels(t.sandbox) == ["1", "notes"], lambda: labels(t.sandbox))


def test_rename(t, s, three):
    t.prefix("shift+t")
    t.wait_for("rename tab")
    t.keys("ctrl+c")
    t.type("renamed")
    t.keys("enter")
    wait_until(lambda: active(s) == "renamed", lambda: labels(s))


def test_close(t, s, three):
    t.prefix("shift+x")
    confirm(t, "three — 1 window")
    wait_until(lambda: labels(s) == ["1", "two"], lambda: labels(s))


def test_drag_reorders(t, s, three):
    x, y = t.at("three")
    t.drag((x, y), (t.find("bash")[0][0], y))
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
    confirm(t, "two — 1 window")
    wait_until(lambda: labels(s) == ["1", "three"], lambda: labels(s))


def test_tabs_are_called_after_what_runs_in_them(t, s):
    assert bar(t).startswith(" bash ×  +"), bar(t)
    # A tool, and a second window beside it.
    new_tab(t)
    shell = s.focused()
    s.cli("files", "--new-pane", "--from-pane", shell, s.project)
    wait_until(lambda: "▏bash▕ files × " in bar(t), lambda: bar(t))
    s.cli("pane", "close", shell)
    wait_until(lambda: "▏bash▕ files ×  +" in bar(t), lambda: bar(t))
    # A shell that has gone elsewhere is told from the others by its folder.
    new_tab(t)
    t.run("cd src; echo at-$((1))", shows="at-1")
    wait_until(lambda: " src × " in bar(t), lambda: bar(t))
    t.run("cd ~; echo at-$((2))", shows="at-2")
    wait_until(lambda: " files▕ bash × " in bar(t), lambda: bar(t))
    # An agent, with its state, also while another tab is open.
    s.cli("pane", "report-agent", s.focused(), "--source", "test", "--agent", "claude", "--state", "working")
    wait_until(lambda: " claude ◐ × " in bar(t), lambda: bar(t))
    pane = s.focused()
    t.prefix("1")
    for state, circle in (("working", "◐"), ("blocked", "●")):
        s.cli("pane", "report-agent", pane, "--source", "test", "--agent", "claude", "--state", state)
        wait_until(lambda: f" claude {circle}▕" in bar(t), lambda: bar(t))
    # A name somebody gave it wins; without one it names itself again.
    rename(t, "build")
    wait_until(lambda: " build × " in bar(t), lambda: bar(t))
    rename(t, "")
    wait_until(lambda: " bash × " in bar(t), lambda: bar(t))


def test_only_the_open_tab_is_filled(t, s):
    """Every tab has a low box; that of the open one is orange from edge to edge."""
    new_tab(t)
    x, y = t.find("bash")[0]
    open_x, _ = t.find("bash ×")[0]
    beside = t.cell(t.cols - 2, 0)["bg"]
    assert t.cell(x, y)["bg"] == beside and t.cell(open_x, y)["bg"] == "#db8b43"
    assert t.cell(open_x, y)["bold"] and not t.cell(x, y)["bold"]
    assert bar(t).startswith("▏bash▕ bash ×  +"), bar(t)
    above, below = (t.lines()[row][28:].rstrip() for row in (0, 2))
    assert (above, below) == ("▁" * 14, "▔" * 14)
    assert [t.cell(at, y)["bg"] for at in (open_x - 2, open_x - 1, open_x + 6, open_x + 7)] == [beside, "#db8b43", "#db8b43", beside]
    assert {t.cell(open_x, row)["fg"] for row in (0, 2)} == {"#db8b43"} != {t.cell(x, row)["fg"] for row in (0, 2)}
    t.click(x + 1, y)
    wait_until(lambda: t.cell(t.find("bash")[0][0], y)["bg"] == "#db8b43", t.screen)


def test_the_mark_closes_the_open_tab_after_a_question(t, s, three):
    """A slip of the mouse closes nothing: it takes a second, other answer."""
    x, y = t.at(" × ")
    t.click(x, y)
    t.wait_for("Close tab?", "three — 1 window", "confirm", "cancel")
    for answer in (lambda: t.keys("esc"), lambda: t.click_text("esc cancel"), lambda: t.click(x + 20, y + 30)):
        t.wait_for("Close tab?")
        t.settle(quiet=0.5)
        answer()
        t.wait_gone("Close tab?")
        assert labels(s) == ["1", "two", "three"]
        t.settle(quiet=0.5)
        t.click(x, y)
    # The keys went to the question, and after it they go to the shell again.
    t.wait_for("Close tab?")
    t.keys("esc")
    t.wait_gone("Close tab?")
    t.run("echo still-$((1))", shows="still-1")
    # Clicked twice in a row the question stays; its button closes the tab.
    t.click(x, y)
    t.click(x, y)
    t.settle(quiet=0.5)
    assert t.shows("Close tab?") and len(s.tabs()) == 3, t.screen()
    t.click_text("confirm")
    wait_until(lambda: labels(s) == ["1", "two"], lambda: labels(s))


def test_a_setting_closes_tabs_without_a_question(start):
    t = start(config="[ui]\nconfirm_close = false\n")
    s = t.sandbox
    for _ in range(3):
        new_tab(t)
    # Clicked twice in a row it does not take the next tab along.
    x, y = t.at(" × ")
    t.click(x, y)
    t.click(x, y)
    t.settle(quiet=0.5)
    assert len(s.tabs()) == 3 and not t.shows("Close tab?"), t.screen()


def test_a_double_click_renames(t, s, three):
    x, y = t.at("two")
    t.click(x, y)
    t.click(x, y)
    t.wait_for("rename tab")
    t.type("more ")
    t.keys("enter")
    wait_until(lambda: "twomore" in labels(s) or "two more" in labels(s), lambda: labels(s))
    # Of a tab that names itself the name goes with the first letter.
    time.sleep(0.5)
    x, y = t.find("bash")[0]
    t.click(x, y)
    t.click(x, y)
    t.wait_for("rename tab")
    t.type("first")
    t.keys("enter")
    wait_until(lambda: labels(s)[0] == "first", lambda: labels(s))


def test_closing_says_what_would_be_lost(t, s):
    new_tab(t)
    agent = s.focused()
    s.cli("pane", "report-agent", agent, "--source", "test", "--agent", "claude", "--state", "working")
    wait_until(lambda: "claude ◐" in bar(t), lambda: bar(t))
    t.click(*t.at(" × "))
    t.wait_for("Close tab?", " claude is working")
    t.keys("esc")
    t.wait_gone("Close tab?")
    assert len(s.tabs()) == 2
    # By key as well. An idle agent loses nothing.
    t.prefix("shift+x")
    t.wait_for("Close tab?")
    t.keys("esc")
    t.wait_gone("Close tab?")
    s.cli("pane", "report-agent", agent, "--source", "test", "--agent", "claude", "--state", "idle")
    wait_until(lambda: "◐" not in bar(t), lambda: bar(t))
    t.prefix("v")
    s.wait_panes(3)
    t.prefix("shift+x")
    confirm(t, "— 2 windows")
    wait_until(lambda: len(s.tabs()) == 1, lambda: labels(s))

    # Changes in an editor that are not saved.
    new_tab(t)
    shell = s.focused()
    s.cli("edit", "--new-pane", "--from-pane", shell, s.project / "docs.md")
    s.wait_panes(3)
    s.cli("pane", "close", shell)
    wait_until(lambda: " edit × " in bar(t), lambda: bar(t))
    t.settle()
    t.type("x")
    t.settle(quiet=0.5)
    t.click(*t.at(" × "))
    confirm(t, "edit — unsaved changes in the editor")
    wait_until(lambda: len(s.tabs()) == 1, lambda: labels(s))


def test_long_names_get_shorter_before_the_tabs_scroll(start):
    t = start(cols=110)
    s = t.sandbox
    rename(t, "a-rather-long-name")
    for _ in range(3):
        new_tab(t)
        rename(t, "a-rather-long-name")
    wait_until(lambda: bar(t).count("…") == 3, lambda: bar(t))
    assert bar(t).endswith("▕ a-rather-long-name ×  +"), bar(t)
    assert "a-rather-long-name ×" in bar(t), "the open tab keeps its whole name"
    assert " < " not in bar(t)
    t.prefix("1")
    wait_until(lambda: bar(t).startswith(" a-rather-long-name × "), lambda: bar(t))
    for _ in range(7):
        new_tab(t)
    wait_until(lambda: " < " in bar(t) and " > " in bar(t), lambda: bar(t))
    assert " bash × " in bar(t), "the open tab is in view"


def test_a_low_window_keeps_the_tabs_in_one_row(t, s):
    """Three rows are too many there; the windows get two of them back."""
    new_tab(t)
    t.resize(120, 20)
    wait_until(lambda: t.lines()[0][28:].startswith("▏bash▕ bash ×  +"), t.screen)
    wait_until(lambda: sum(r["height"] for r in s.rects().values()) == 19, lambda: s.rects())
    t.settle()
    t.click(*t.find("bash")[0])
    wait_until(lambda: active(s) == "1", "click shows the tab")
    t.resize(120, 30)
    wait_until(lambda: t.lines()[0][28:].startswith("▁" * 14), t.screen)
    wait_until(lambda: sum(r["height"] for r in s.rects().values()) == 27, lambda: s.rects())
