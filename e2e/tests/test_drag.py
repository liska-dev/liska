"""Moving panes with the mouse (SPEC 6.6)."""
import pytest

from liska_e2e import wait_until

LEFT, RIGHT = "w1:p1", "w1:p2"


def split(t):
    t.prefix("v")
    t.sandbox.wait_panes(2)
    t.settle()


def rename(t, name):
    t.prefix("shift+p")
    t.wait_for("rename pane")
    t.type(name)
    t.keys("enter")
    t.wait_gone("rename pane")
    t.wait_for(f" {name} ")
    t.settle()


def second_tab(t):
    t.prefix("c")
    wait_until(lambda: len(t.sandbox.tabs()) == 2, "a second tab")
    t.prefix("1")
    wait_until(lambda: t.sandbox.tabs()[0]["focused"], "back on the first tab")
    t.settle()


@pytest.mark.parametrize("edge,across,down,axis,first", [
    ("left", 0.03, 0.5, "x", LEFT), ("right", 0.97, 0.5, "x", RIGHT), ("top", 0.5, 0.05, "y", LEFT), ("bottom", 0.5, 0.95, "y", RIGHT)])
def test_alt_drag_docks_on_an_edge(t, s, edge, across, down, axis, first):
    split(t)
    t.run("echo kept-$((1))", shows="kept-1")
    t.drag(t.spot(LEFT), t.spot(RIGHT, across, down), hold="alt")
    other = "y" if axis == "x" else "x"
    wait_until(lambda: (r := s.rects())[first][axis] == 0 and r[LEFT][axis] != r[RIGHT][axis] and r[LEFT][other] == r[RIGHT][other], lambda: s.rects())
    assert "kept-1" in s.text(RIGHT)


def test_centre_shows_swap_then_swaps(t, s):
    split(t)
    t.drag(t.spot(LEFT), t.spot(RIGHT), hold="alt", drop=False)
    t.wait_for("swap")
    t.release(hold="alt")
    wait_until(lambda: s.rects()[RIGHT]["x"] == 0, lambda: s.rects())
    t.wait_gone("swap")


def test_title_is_a_handle_without_alt(t, s):
    split(t)
    rename(t, "handle")
    # The tab is called after it as well; the handle is the one on the frame.
    title = next(hit for hit in t.find("handle") if hit[1] == 3 and hit[0] > 28)
    t.drag(title, t.spot(LEFT))
    wait_until(lambda: s.rects()[RIGHT]["x"] == 0, lambda: s.rects())


def test_every_pane_can_be_moved_by_its_name(t, s):
    """No name given: the frame names the shell, and the name is the handle."""
    split(t)
    x, y = next(hit for hit in t.find(" bash ") if hit[1] == 3 and hit[0] > 80)
    t.drag((x + 2, y), t.spot(LEFT))
    wait_until(lambda: s.rects()[RIGHT]["x"] == 0, lambda: s.rects())


def test_escape_cancels(t, s):
    split(t)
    before = s.rects()
    t.drag(t.spot(LEFT), t.spot(RIGHT), hold="alt", drop=False)
    t.wait_for("swap")
    t.keys("esc")
    t.wait_gone("swap")
    t.release(hold="alt")
    t.settle()
    assert s.rects() == before


def test_drop_outside_any_zone_cancels(t, s):
    split(t)
    before = s.rects()
    t.drag(t.spot(LEFT), t.spot(RIGHT), (5, 12), hold="alt")
    t.settle()
    assert s.rects() == before


def test_drop_on_a_tab_moves_the_pane_there(t, s):
    split(t)
    second_tab(t)
    target = s.tabs()[1]["tab_id"]
    t.drag(t.spot(LEFT), t.at("│ bash │"), hold="alt")
    wait_until(lambda: {p["pane_id"]: p["tab_id"] for p in s.panes()}[LEFT] == target, lambda: s.panes())


def test_moving_the_last_pane_closes_its_tab(t, s):
    second_tab(t)
    t.drag(t.spot(LEFT), t.at("│ bash │"), hold="alt")
    wait_until(lambda: len(s.tabs()) == 1, lambda: s.tabs())
    assert len(s.panes()) == 2


def test_no_drag_while_zoomed(t, s):
    split(t)
    t.prefix("z")
    t.wait_for("Z ×")
    t.drag((60, 10), (30, 40), hold="alt")
    t.prefix("z")
    t.wait_gone("Z ×")
    assert s.rects()[LEFT]["x"] == 0 and s.rects()[RIGHT]["x"] > 0


def test_modifier_none_turns_alt_drag_off(start):
    t = start(config='[ui]\npane_drag_modifier = "none"\n')
    split(t)
    before = t.sandbox.rects()
    t.drag(t.spot(LEFT), t.spot(RIGHT), hold="alt")
    t.settle()
    assert t.sandbox.rects() == before


def test_a_second_client_sees_the_move(start):
    one = start()
    split(one)
    two = start(sandbox=one.sandbox)
    one.run("echo mark-$((1))", shows="mark-1")
    two.wait_for("mark-1")
    before = two.find("mark-1")[0][0]
    one.drag(one.spot(LEFT), one.spot(RIGHT), hold="alt")
    wait_until(lambda: (hits := two.find("mark-1")) and hits[0][0] < before, two.screen)


def test_a_single_window_moves_to_another_tab_by_its_name(t, s):
    """Its frame has a name to take hold of; dropped in its own tab it stays."""
    second_tab(t)
    pane, home = s.focused(), next(x["tab_id"] for x in s.tabs() if x["focused"])
    other = next(x["tab_id"] for x in s.tabs() if x["tab_id"] != home)
    t.settle()
    name = t.at("╭─ bash ─")
    t.drag(name, (name[0] + 20, name[1] + 8))
    t.settle()
    assert next(p["tab_id"] for p in s.panes() if p["pane_id"] == pane) == home
    assert len(s.panes()) == 2
    t.drag(name, t.at("│ bash │"))
    wait_until(lambda: {p["tab_id"] for p in s.panes()} == {other}, lambda: s.panes())
    assert len(s.tabs()) == 1
