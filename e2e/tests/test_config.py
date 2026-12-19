"""Config reload, settings, themes, custom commands (SPEC 4, 6.2)."""
from liska_e2e import wait_until


def test_reload_applies_keys_and_layout(t, s):
    s.config.write_text('onboarding = false\n[keys]\nsplit_vertical = "prefix+y"\n[ui]\ntab_bar_position = "bottom"\n')
    t.prefix("shift+r")
    wait_until(lambda: (found := t.find(" 1 ")) and found[0][1] == t.rows - 1, t.screen)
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
    x, y = t.find(" 1 ")[0]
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
    assert screen.count("╭") >= 5  # two cards, two panes, the palette
    x, y = t.find("╭─ command palette")[0]
    assert t.cell(x, y)["fg"] == "#f2914a"
