"""Light themes in a dark terminal, which Liska has to paint itself (SPEC 6.8)."""
import pytest

from liska_e2e import wait_until

LIGHT = ["liska-light", "catppuccin-latte", "tokyo-night-day", "gruvbox-light", "one-light", "solarized-light",
         "kanagawa-lotus", "rose-pine-dawn"]
PAPER = {"liska-light": "#f6f6f5", "gruvbox-light": "#fbf1c7"}

# Every way a program can colour its text, as if it ran on black.
COLOURS = r"""for i in $(seq 0 15); do printf "\e[38;5;${i}mfifteen$i\e[0m "; done; echo
printf '\e[93myellow\e[0m \e[97mwhite\e[0m \e[90mgrey\e[0m \e[1mbold\e[0m \e[2mfaint\e[0m \e[7minverse\e[0m \e[4mline\e[0m\n'
printf '\e[38;2;255;255;255mtrue white\e[0m \e[38;2;204;204;204mtrue grey\e[0m \e[38;2;255;255;150mtrue yellow\e[0m\n'
printf '\e[44mon blue\e[0m \e[48;2;30;30;30mon black\e[0m \e[97;41mwhite on red\e[0m\n'
echo painted-$((40+2))
"""


def cells(t):
    """[column, row, text, foreground, background, inverse] of the whole screen."""
    return t.page.evaluate("""([cols, rows]) => {
        const out = [];
        for (let y = 0; y < rows; y++) for (let x = 0; x < cols; x++) {
            const c = liska.cell(x, y);
            // Only the 16 basic ones matter: what xterm.js has for them.
            const basic = ["#2e3436", "#cc0000", "#4e9a06", "#c4a000", "#3465a4", "#75507b", "#06989a", "#d3d7cf",
                           "#555753", "#ef2929", "#8ae234", "#fce94f", "#729fcf", "#ad7fa8", "#34e2e2", "#eeeeec"];
            const shown = (colour) => (typeof colour === "number" ? basic[colour] ?? null : colour);
            out.push([x, y, c.text, shown(c.fg), shown(c.bg), c.inverse]);
        }
        return out;
    }""", [t.cols, t.rows])


def unpainted(t):
    return [cell[:3] for cell in cells(t) if cell[4] is None]


def contrast(one, other):
    def luminance(colour):
        channels = (int(colour[i:i + 2], 16) / 255 for i in (1, 3, 5))
        r, g, b = (c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels)
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
    a, b = luminance(one), luminance(other)
    return (max(a, b) + 0.05) / (min(a, b) + 0.05)


def faint(t, least):
    """Words in the pane that can hardly be read on what is behind them."""
    return [(x, y, text, fg, bg) for x, y, text, fg, bg, _ in cells(t)
            if x > 28 and 1 < y < t.rows - 1 and text.isalnum() and isinstance(fg, str) and isinstance(bg, str)
            and contrast(fg, bg) < least]


@pytest.mark.parametrize("theme", LIGHT)
def test_a_light_theme_paints_every_cell(start, theme):
    t = start(config=f'[theme]\nname = "{theme}"\n')
    s = t.sandbox
    t.wait_for("$ ")
    t.prefix("v")
    s.wait_panes(2)
    t.settle()
    assert unpainted(t) == []
    s.write("colours.sh", COLOURS)
    t.run("bash colours.sh", shows="painted-42")
    t.settle()
    assert unpainted(t) == []
    # Solarized's own text has a contrast of 4.1 on its paper.
    assert faint(t, 4.0) == [], t.screen()


def test_changing_to_a_light_theme_and_back(t, s):
    """As in the settings: every step shows at once, in the window and in the shell."""
    def choose(theme):
        t.prefix("s")
        t.wait_for("settings", "liska-light")
        t.click_text(f" {theme} ")
        t.keys("enter")
        t.wait_gone("tab section")
        t.settle()

    assert unpainted(t), "a dark theme leaves a dark terminal as it is"
    for theme in ("gruvbox-light", "liska-light"):
        choose(theme)
        wait_until(lambda: not unpainted(t), lambda: f"{theme}: {unpainted(t)[:5]}\n{t.screen()}")
        assert t.cell(100, 20)["bg"] == PAPER[theme]
        # What is typed and printed now goes to the screen by a shorter way.
        t.run(f"echo typed-{theme}-$((1))", shows=f"typed-{theme}-1")
        t.run("seq 60", shows="60")
        assert unpainted(t) == []
    choose("dracula")
    wait_until(lambda: t.cell(100, 20)["bg"] is None, lambda: t.cell(100, 20))


def test_dialogs_menus_and_the_hidden_sidebar_are_painted(start):
    t = start(config='[theme]\nname = "solarized-light"\n')
    t.wait_for("$ ")
    for key, shows in (("?", "keys"), ("a", "command palette"), ("g", "go to"), ("w", "NAVIGATE")):
        t.prefix(key)
        t.wait_for(shows)
        t.settle()
        assert unpainted(t) == [], key
        t.keys("esc")
        t.wait_gone(shows)
    t.prefix("b")
    t.wait_gone("workspaces")
    t.settle()
    assert unpainted(t) == []
    t.resize(50, 20)
    t.settle()
    assert unpainted(t) == []


def test_the_cursor_can_be_seen_on_the_painted_background(start):
    t = start(config='[theme]\nname = "liska-light"\n')
    t.wait_for("$ ")
    t.settle()
    # The shell's prompt, not the `$` icon of its window in the sidebar at the left.
    x, y = max(t.find("$ "))
    cursor = t.cell(x + 2, y)
    assert cursor["inverse"] and contrast(cursor["fg"], cursor["bg"]) > 4.5, cursor


ASK = r"""stty raw -echo min 0 time 10; printf '\e]11;?\a'; answer=$(dd bs=64 count=1 2>/dev/null | tr -d '\033\007\\'); stty sane
echo "background ${answer#]11;} end"
"""


def test_programs_learn_the_painted_background(start):
    """So that an editor started in a light Liska chooses its light colours."""
    t = start(config='[theme]\nname = "solarized-light"\n')
    t.wait_for("$ ")
    t.sandbox.write("ask.sh", ASK)
    t.run("bash ask.sh", shows="background rgb:fdfd/f6f6/e3e3 end")


def test_the_panel_background_can_be_left_to_the_terminal(start):
    t = start(config='[theme]\nname = "liska-light"\n[theme.custom]\npanel_bg = "reset"\n')
    t.wait_for("$ ")
    t.settle()
    assert t.cell(100, 20)["bg"] is None


def test_a_dark_theme_in_a_light_terminal_is_painted_too(start):
    t = start(light=True)
    t.wait_for("$ ")
    t.settle()
    wait_until(lambda: not unpainted(t), lambda: unpainted(t)[:5])
    assert t.cell(100, 20)["bg"] == "#181818"
    assert faint(t, 4.5) == []
