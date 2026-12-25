"""Going through the themes in the settings: all of Liska shows each at once (SPEC 6.8)."""
import time

import pytest

from liska_e2e import wait_until

# In the order of the list, dark and light in turn, and the terminal's own colours.
WALK = ["liska-light", "catppuccin", "catppuccin-latte", "terminal", "tokyo-night", "tokyo-night-day", "dracula"]
PLAIN = "[ui]\npane_scrollbars = false\n"  # whether a column is kept for one is up to chance here


def fill(t):
    """Two shells, a file manager, the git pane and the viewer, all in view."""
    s = t.sandbox
    s.write("README.md", "# Title\n\nSome **bold** text, `code` and a [link](docs.md).\n\n- one\n- two\n")
    for command, path in (("files", "."), ("git", "."), ("view", "README.md")):
        s.cli(command, "--new-pane", "--from-pane", "w1:p1", s.project / path)
    s.wait_panes(4)
    s.cli("pane", "split", "w1:p1", "--direction", "down", "--no-focus")
    s.wait_panes(5)
    t.wait_for("docs.md", "─ Changes", "Title")
    t.settle(quiet=0.6)


def outside(t):
    """Where every cell is that the settings window, in the middle, leaves in view."""
    return [(x, y) for y in range(t.rows) for x in range(t.cols)
            if not (abs(x - t.cols / 2) < 41 and abs(y - t.rows / 2) < 13)]


def around(t):
    """The colours of those cells, in the same order."""
    return t.page.evaluate("""([cols, rows]) => {
        const out = [];
        for (let y = 0; y < rows; y++) for (let x = 0; x < cols; x++) {
            if (Math.abs(x - cols / 2) < 41 && Math.abs(y - rows / 2) < 13) continue;
            const c = liska.cell(x, y);
            out.push(`${c.text.trim() ? c.fg : ""}/${c.bg}`);
        }
        return out;
    }""", [t.cols, t.rows])


def open_settings(t):
    t.prefix("s")
    t.wait_for("settings", "liska-light")
    t.settle()


def different(t, expected):
    now = around(t)
    wrong = [(xy, a, b) for xy, a, b in zip(outside(t), now, expected) if a != b]
    lines = t.lines()
    rows = {}
    for (x, y), _, _ in wrong:
        rows.setdefault(y, []).append(x)
    where = "; ".join(f"row {y} x {min(xs)}-{max(xs)} {lines[y][min(xs):max(xs) + 1]!r}"
                      for y, xs in sorted(rows.items())[:6])
    return f"{len(wrong)} of {len(expected)} cells, such as {[w[1:] for w in wrong[:3]]}, at {where}\n{t.screen()}"


@pytest.fixture(scope="module")
def looks():
    return {}


def look_of(start, looks, theme):
    """Liska started in `theme`, with the same panes and its settings open."""
    if theme not in looks:
        t = start(config=PLAIN + f'[theme]\nname = "{theme}"\n')
        fill(t)
        open_settings(t)
        looks[theme] = around(t)
        t.close()
    return looks[theme]


def test_every_theme_shows_everywhere_at_once(start, looks):
    expected = {theme: look_of(start, looks, theme) for theme in ["liska", *WALK]}
    t = start(config=PLAIN)
    fill(t)
    open_settings(t)
    assert around(t) == expected["liska"], different(t, expected["liska"])
    saved = t.sandbox.config.read_text()
    slowest = 0
    for theme in WALK:
        t.keys("down")
        begun = time.monotonic()
        wait_until(lambda: around(t) == expected[theme], lambda: f"{theme}: {different(t, expected[theme])}", timeout=3)
        slowest = max(slowest, time.monotonic() - begun)
    assert slowest < 1, f"took {slowest:.2f} s"
    # Back up by one, then all the way back with escape; nothing was saved.
    t.keys("up")
    wait_until(lambda: around(t) == expected["tokyo-night-day"], lambda: different(t, expected["tokyo-night-day"]), timeout=3)
    assert t.sandbox.config.read_text() == saved
    t.keys("esc")
    t.wait_gone("tab section")
    open_settings(t)
    wait_until(lambda: around(t) == expected["liska"], lambda: different(t, expected["liska"]), timeout=3)
    assert t.sandbox.config.read_text() == saved


def test_quick_steps_end_at_the_theme_chosen(start, looks):
    expected = look_of(start, looks, "dracula")
    t = start(config=PLAIN)
    fill(t)
    open_settings(t)
    for _ in WALK:
        t.keys("down")
    wait_until(lambda: around(t) == expected, lambda: different(t, expected), timeout=3)
    t.keys("enter")
    t.wait_gone("tab section")
    wait_until(lambda: 'name = "dracula"' in t.sandbox.config.read_text(), t.sandbox.config.read_text)
    open_settings(t)
    wait_until(lambda: around(t) == expected, lambda: different(t, expected), timeout=3)
    assert not t.shows("does not support", "rejected"), t.screen()


def test_a_click_previews_and_a_closed_window_takes_it_back(start):
    t = start(config=PLAIN)
    fill(t)
    other = start(sandbox=t.sandbox)
    other.settle(quiet=0.6)
    before = around(other)
    open_settings(t)
    t.click_text("dracula")
    files = lambda: other.cell(*other.at("docs.md"))["bg"]
    wait_until(lambda: files() == "#282a36", files)
    t.close()
    wait_until(lambda: around(other) == before, lambda: different(other, before), timeout=5)


def test_the_panel_has_the_background_of_the_file_manager(start):
    for theme in ("liska", "dracula", "solarized-light", "terminal"):
        t = start(config=f'[theme]\nname = "{theme}"\n')
        t.prefix("f")
        t.wait_for("docs.md")
        t.settle()
        x, y = t.at("docs.md")
        tool = t.cell(x + 12, y + 8)["bg"]
        for at in ((0, 0), (3, 1), (14, 30), (27, 20), (20, t.rows - 1)):
            assert t.cell(*at)["bg"] == tool, (theme, at, tool)
        t.close()
