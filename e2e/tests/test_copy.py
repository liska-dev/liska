"""Selecting, copy mode, scrollback (SPEC 4)."""
from liska_e2e import wait_until


def copied(t, text):
    wait_until(lambda: t.clipboard() == text, lambda: f"{text!r} copied, have {t.clipboard()!r}")


def test_drag_selects_and_copies(t):
    t.run("echo alpha $((40+2)) beta", shows="alpha 42 beta")
    x, y = t.find("alpha 42 beta")[0]
    t.drag((x, y), (x + len("alpha 42") - 1, y))
    copied(t, "alpha 42")
    t.wait_for("copied to clipboard")


def test_double_click_copies_a_word(t):
    t.run("echo alpha $((40+2))beta", shows="42beta")
    t.click(*t.find("42beta")[0], count=2)
    copied(t, "42beta")


def test_copy_mode_by_keyboard(t):
    t.run("echo alpha $((40+2)) beta", shows="alpha 42 beta")
    t.settle()
    t.prefix("[")
    t.wait_for("COPY")
    t.keys("k", "0", "v", "e", "y")
    copied(t, "alpha")
    t.wait_gone("COPY")


def test_copy_mode_search_reaches_scrollback(t):
    t.run("echo needle-$((40+2)); seq 1 300; echo end-$((1+1))", shows="end-2")
    assert not t.shows("needle-42")
    t.prefix("[")
    t.wait_for("COPY")
    t.keys("?")
    t.type("needle-42")
    t.keys("enter")
    t.wait_for("needle-42")


def test_wheel_scrolls_back_and_typing_returns(t):
    t.run("seq 1 300; echo end-$((1+1))", shows="end-2")
    t.wheel(60, 20, -5)
    t.wait_gone("end-2")
    t.type("e")
    t.wait_for("end-2")


def test_wide_characters_line_up(t):
    t.run("printf '漢字|\\nabcd|\\n'; echo done-$((1))", shows="done-1")
    x, y = t.at("漢字|", nth=-1)[0] - 1, t.find("漢字|")[-1][1]
    assert [x, y + 1] == t.find("abcd|")[-1]
    assert t.cell(x + 4, y)["text"] == t.cell(x + 4, y + 1)["text"] == "|"


def test_edit_scrollback_opens_the_text_in_an_editor(start):
    t = start(env={"EDITOR": "less", "VISUAL": ""})
    t.run("echo history-$((40+2))", shows="history-42")
    t.prefix("e")
    t.sandbox.wait_panes(2)
    t.wait_for("history-42")
