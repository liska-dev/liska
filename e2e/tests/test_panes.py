"""Splits, focus, zoom, resize, rename, close, menus (SPEC 4)."""
import pytest

from liska_e2e import wait_until


def palette(t, action):
    t.prefix("a")
    t.wait_for("command palette")
    t.type(action)
    t.wait_for(f"> {action}")
    t.keys("enter")
    t.wait_gone("command palette")


@pytest.fixture
def two(t, s):
    """Two panes side by side; returns their ids, left then right. The right one has focus."""
    t.prefix("v")
    s.wait_panes(2)
    wait_until(lambda: s.focused() == "w1:p2", "focus on the new pane")
    t.settle()
    return "w1:p1", "w1:p2"


def test_split_right_and_down(t, s, two):
    left, right = two
    t.prefix("minus")
    s.wait_panes(3)
    rects = s.rects()
    below = rects["w1:p3"]
    assert rects[right]["x"] == below["x"] > rects[left]["x"] and below["y"] > rects[right]["y"] == 0


def corner(t, pane):
    """The top left corner of a pane's frame, with its colour."""
    return t.cell(*t.spot(pane, 0, 0))


def test_focus_moves_by_key(t, s, two):
    left, right = two
    focus = corner(t, right)
    assert focus["text"] == "╭" and corner(t, left)["fg"] != focus["fg"], (focus, corner(t, left))

    def focused(pane):
        # The client must show the move too: it sends the next one from the
        # pane it shows as focused.
        return s.focused() == pane and corner(t, pane)["fg"] == focus["fg"]

    for key, pane in (("h", left), ("l", right), ("tab", left), ("shift+tab", right)):
        t.prefix(key)
        wait_until(lambda: focused(pane), lambda: f"{key} focuses {pane}:\n{t.screen()}")
    t.prefix("minus")
    s.wait_panes(3)
    wait_until(lambda: focused("w1:p3"), lambda: f"the new pane has the focus:\n{t.screen()}")
    t.prefix("k")
    wait_until(lambda: focused(right), lambda: f"k moves up:\n{t.screen()}")
    t.prefix("j")
    wait_until(lambda: focused("w1:p3"), lambda: f"j moves down:\n{t.screen()}")


def test_click_focuses_and_typing_goes_there(t, s, two):
    left, right = two
    t.click(*t.spot(left))
    wait_until(lambda: s.focused() == left, "click focuses the pane")
    t.run("echo typed-$((1))", shows="typed-1")
    assert "typed-1" in s.text(left) and "typed-1" not in s.text(right)


def test_last_pane_returns_to_the_previous_one(t, s, two):
    t.prefix("h")
    wait_until(lambda: s.focused() == two[0], "focus left")
    palette(t, "Last pane")
    wait_until(lambda: s.focused() == two[1], "back to the right pane")


def test_zoom_fills_the_tab_and_returns(t, s, two):
    t.run("echo zoomed-$((1))", shows="zoomed-1")
    t.prefix("z")
    t.wait_for("Z ×")
    t.settle()
    frames = lambda: t.lines()[1][28:].count("╭")  # right of the sidebar
    assert frames() == 1
    t.prefix("z")
    t.wait_gone("Z ×")
    wait_until(lambda: frames() == 2, "both panes are back")


def test_drag_border_resizes(t, s, two):
    left, right = two
    before = s.rects()[left]["width"]
    x, y = t.spot(right, 0, 0.5)
    t.drag((x, y), (x - 15, y))
    wait_until(lambda: s.rects()[left]["width"] == before - 15, lambda: s.rects())


def test_resize_mode(t, s, two):
    before = s.rects()[two[0]]["width"]
    t.prefix("r")
    t.wait_for("RESIZE")
    t.keys("h", "h")
    wait_until(lambda: s.rects()[two[0]]["width"] < before, lambda: s.rects())
    t.keys("esc")
    t.wait_gone("RESIZE")


def test_rename_shows_on_the_border(t, two):
    t.prefix("shift+p")
    t.wait_for("rename pane")
    t.type("build log")
    t.keys("enter")
    t.wait_gone("rename pane")
    t.wait_for(" build log ")


def test_close_pane_ends_its_program(t, s, two):
    t.run("sleep 301", shows="sleep 301")
    t.prefix("x")
    s.wait_panes(1)
    wait_until(lambda: not any(b"301" in open(f"/proc/{p}/cmdline", "rb").read() for p in s.processes()), "sleep is gone")


def test_exit_closes_the_pane(t, s, two):
    t.run("exit")
    s.wait_panes(1)


@pytest.mark.parametrize("action", ["Swap pane left", "Swap pane right", "Swap pane up", "Swap pane down"])
def test_swap_keeps_programs_running(t, s, action):
    vertical = action.endswith(("up", "down"))
    t.run("echo first-$((1))", shows="first-1")
    t.prefix("minus" if vertical else "v")
    s.wait_panes(2)
    if action.endswith(("right", "down")):
        t.prefix("k" if vertical else "h")
        wait_until(lambda: s.focused() == "w1:p1", "focus on the first pane")
    axis = "y" if vertical else "x"
    assert s.rects()["w1:p1"][axis] == 0
    palette(t, action)
    wait_until(lambda: s.rects()["w1:p2"][axis] == 0, lambda: s.rects())
    assert "first-1" in s.text("w1:p1")


@pytest.mark.parametrize("action,edge", [("left", "width"), ("right", "width"), ("up", "height"), ("down", "height")])
def test_resize_actions(t, s, action, edge):
    t.prefix("v" if edge == "width" else "minus")
    s.wait_panes(2)
    before = s.rects()["w1:p1"][edge]
    palette(t, f"Resize pane {action}")
    wait_until(lambda: s.rects()["w1:p1"][edge] != before, lambda: s.rects())
    assert (s.rects()["w1:p1"][edge] > before) == (action in ("right", "down"))


def test_clear_pane(t):
    t.run("seq 1 200; echo end-$((1+1))", shows="end-2")
    palette(t, "Clear pane")
    t.wait_gone("200")


def test_context_menu_splits_renames_zooms_and_closes(t, s):
    def choose(item):
        t.click(*t.spot(s.focused()), button="right")
        t.wait_for("Close pane")
        t.click_text(item)
        t.wait_gone("Send right-clicks to pane")

    choose("Split right")
    s.wait_panes(2)
    choose("Split down")
    s.wait_panes(3)
    choose("Zoom")
    t.wait_for("Z ×")
    t.prefix("z")
    t.wait_gone("Z ×")
    choose("Rename pane")
    t.wait_for("rename pane")
    t.keys("esc")
    t.wait_gone("rename pane")
    choose("Close pane")
    s.wait_panes(2)


def test_context_menu_shows_keys_and_ends_with_close(t):
    t.click(*t.spot("w1:p1"), button="right")
    t.wait_for("Close pane", "ctrl+b x", "Split right", "ctrl+b v")
    last = max(y for label in ("Split right", "Zoom", "Command palette", "Close pane") for _, y in t.find(label))
    assert t.find("Close pane")[0][1] == last
    t.keys("esc")


def frame(t, name, nth=0):
    """Where a pane's frame starts, its colour, and how far its top line goes."""
    x, y = t.find(f"╭─ {name} ─")[nth]
    row = t.lines()[y]
    return (x, y), t.cell(x, y)["fg"], row.rindex("╮")


def test_a_single_window_has_the_frame_of_two(t, s):
    """The same corner, colour and name; only its other end moves."""
    t.wait_for("╭─ bash ─")
    alone = frame(t, "bash")
    assert t.lines()[-1].rstrip().endswith("─╯"), t.screen()
    t.prefix("v")
    s.wait_panes(2)
    wait_until(lambda: len(t.find("╭─ bash ─")) == 2, t.screen)
    t.settle()
    left, right = frame(t, "bash"), frame(t, "bash", 1)
    assert left[0] == alone[0]
    assert right[1:] == alone[1:]  # the focused one
    t.prefix("x")
    s.wait_panes(1)
    wait_until(lambda: len(t.find("╭─ bash ─")) == 1 and frame(t, "bash") == alone, t.screen)


def test_a_new_tab_and_a_tool_alone_have_a_frame_too(t, s):
    t.prefix("c")
    wait_until(lambda: len(s.tabs()) == 2, lambda: s.tabs())
    t.wait_for("╭─ bash ─")
    t.prefix("f")
    t.wait_for("╭─ files ─")
    shell = next(p["pane_id"] for p in s.panes() if p["tab_id"] == s.tabs()[1]["tab_id"])
    s.cli("pane", "close", shell)
    wait_until(lambda: len(s.panes()) == 2, lambda: s.panes())
    t.wait_gone("╭─ bash ─")
    t.wait_for("╭─ files ─")


def test_auto_leaves_the_frame_out_of_a_single_window(start):
    t = start(config='[ui]\npane_borders = "auto"\n')
    t.wait_for("$ ")
    assert "╭─ bash ─" not in t.screen()
    t.prefix("v")
    t.sandbox.wait_panes(2)
    wait_until(lambda: len(t.find("╭─ bash ─")) == 2, t.screen)


def test_a_program_asking_for_focus_reports_late_hears_where_the_focus_is(t, s):
    """It switches them on a second after its window lost the focus, as a tool may that is still
    starting: it is told at once, then again when the focus comes back."""
    t.run("sleep 1; printf '\\033[?1004h'; cat -v")
    t.prefix("v")
    s.wait_panes(2)
    t.wait_for("^[[O")
    t.prefix("h")
    t.wait_for("^[[I")
