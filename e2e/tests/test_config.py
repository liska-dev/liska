"""Config reload, settings, themes, custom commands (SPEC 4, 6.2)."""
import pytest

from liska_e2e import wait_until


def test_reload_applies_keys_and_layout(t, s):
    s.config.write_text('onboarding = false\n[keys]\nsplit_vertical = "prefix+y"\n[ui]\ntab_bar_position = "bottom"\n')
    t.prefix("shift+r")
    wait_until(lambda: (found := t.find("bash ×")) and found[0][1] == t.rows - 1, t.screen)
    t.settle()
    t.prefix("y")
    s.wait_panes(2)


def test_broken_config_keeps_the_old_one_and_says_so(t, s):
    s.config.write_text("broken = = 1\n")
    t.prefix("shift+r")
    t.wait_for("config.toml invalid; keeping current config")
    t.prefix("v")
    s.wait_panes(2)


def test_settings_changes_the_theme(t, s):
    t.prefix("s")
    t.wait_for("settings", "catppuccin")
    x, y = t.find("bash ×")[0]
    before = t.cell(x, y)["bg"]
    t.click_text("dracula")
    t.keys("enter")
    wait_until(lambda: 'dracula' in s.config.read_text(), t.screen)
    t.keys("esc")
    wait_until(lambda: t.cell(x, y)["bg"] != before, "the tab bar changes colour")


def test_tools_use_liskas_theme(start):
    colours = []
    for theme in ("dracula", "gruvbox"):
        t = start(config=f'[theme]\nname = "{theme}"\n')
        t.prefix("f")
        t.wait_for("docs.md")
        t.settle()
        colours.append(t.cell(*t.at("docs.md"))["bg"])
    assert colours[0] != colours[1]


TOOLS = {
    "files": ("files", "."),
    "git": ("git", "."),
    "not a repository": ("git", "/usr"),
    "markdown": ("view", "README.md"),
    "code": ("view", "src/app.py"),
    "editor": ("edit", "src/app.py"),
}


def open_tool(t, name):
    """The tool alone in the tab, in a project with code and a change to show."""
    s = t.sandbox
    s.write("src/app.py", "# Says hello.\ndef hello(name):\n    return f\"hello {name}\"\n")
    s.write("README.md", "# Title\n\nSome **bold** text, `code` and a [link](docs.md).\n\n```python\nprint(1)\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n")
    command, path = TOOLS[name]
    s.cli(command, "--new-pane", s.project / path)
    s.wait_panes(2)
    s.cli("pane", "close", "w1:p1")
    s.wait_panes(1)
    # It has a background, and has drawn itself as wide as the pane is now.
    wait_until(lambda: all(t.cell(t.cols - 4, y)["bg"] for y in (2, t.rows - 3)), t.screen)
    t.settle(quiet=0.5)


def colours(t):
    """Foreground and background of every cell right of the sidebar, below the tabs."""
    return t.page.evaluate("""([cols, rows]) => {
        const out = [];
        for (let y = 1; y < rows; y++) for (let x = 28; x < cols; x++) {
            const c = liska.cell(x, y);
            out.push(`${c.char === " " ? "" : c.fg}/${c.bg}`);
        }
        return out;
    }""", [t.cols, t.rows])


@pytest.mark.parametrize("theme", ["catppuccin", "catppuccin-latte"])  # dark as before, and light
@pytest.mark.parametrize("tool", TOOLS)
def test_an_open_tool_follows_a_new_theme(start, tool, theme):
    """Changed in the settings, every cell looks as in a tool started in that theme."""
    # Whether a column is kept for a scrollbar is up to chance here.
    plain = "[ui]\npane_scrollbars = false\n"
    new = start(config=plain + '[theme]\nname = "THEME"\n'.replace("THEME", theme))
    open_tool(new, tool)
    expected = colours(new)
    t = start(config=plain)
    open_tool(t, tool)
    assert colours(t) != expected
    t.prefix("s")
    t.wait_for("settings", "catppuccin-latte")
    t.click_text(f" {theme} ")
    t.keys("enter")
    wait_until(lambda: colours(t) == expected, lambda: differences(t, expected), timeout=5)


def differences(t, expected):
    wide = t.cols - 28
    wrong = [(i % wide + 28, i // wide + 1, now, then) for i, (now, then) in enumerate(zip(colours(t), expected)) if now != then]
    return f"{len(wrong)} of {len(expected)} cells, such as {wrong[:6]}\n{t.screen()}"


def test_popup_command_opens_over_the_layout(start):
    t = start(config='[[keys.command]]\nkey = "prefix+u"\ntype = "popup"\ncommand = "echo popped-$((40+2)); read x"\nwidth = "50%"\nheight = "50%"\n')
    t.prefix("u")
    t.wait_for("popped-42")
    assert len(t.sandbox.panes()) == 1
    t.drag((80, 20), (30, 40), hold="alt")
    t.settle()
    assert t.shows("popped-42") and len(t.sandbox.panes()) == 1
    t.keys("enter")
    t.wait_gone("popped-42")


def test_shell_command_runs_in_the_background(start):
    t = start(config='[[keys.command]]\nkey = "prefix+u"\ntype = "shell"\ncommand = "touch $HOME/ran"\n')
    t.prefix("u")
    wait_until((t.sandbox.home / "ran").exists, "the command ran")
    assert len(t.sandbox.panes()) == 1


def test_window_title(t):
    wait_until(lambda: t.title().endswith(": proj"), t.title)


def test_liskas_own_look(t, s):
    """Round frames everywhere, and the fox's orange for what has the focus."""
    t.prefix("v")
    s.wait_panes(2)
    t.prefix("a")
    t.wait_for("command palette")
    screen = t.screen()
    assert not set("┌┐└┘") & set(screen), screen
    assert screen.count("╭") >= 4  # a card, two panes, the palette
    x, y = t.find("╭─ command palette")[0]
    assert t.cell(x, y)["fg"] == "#db8b43"
