"""Shell profiles and their picker (SPEC 6.1)."""
from liska_e2e import wait_until

MISSING = '\nprofiles_detected = true\n[[profiles]]\nname = "bash"\ncommand = "/bin/bash"\n[[profiles]]\nname = "gone"\ncommand = "/no/such/shell"\n'


def test_split_with_a_chosen_profile(t, s):
    t.prefix("shift+v")
    t.wait_for("new pane with profile", "/bin/bash")
    t.type("dash")
    t.wait_gone("/bin/bash")
    t.keys("enter")
    s.wait_panes(2)
    t.wait_gone("new pane with profile")
    t.settle()
    t.run("echo shell-$0", shows="shell-/bin/dash")


def test_new_tab_with_a_chosen_profile(t, s):
    t.prefix("shift+c")
    t.wait_for("new tab with profile")
    t.click_text("/bin/dash")
    wait_until(lambda: len(s.tabs()) == 2, t.screen)
    t.settle()
    t.run("echo shell-$0", shows="shell-/bin/dash")


def test_missing_program_is_marked_and_does_not_open(start):
    t = start(config=MISSING)
    t.prefix("shift+v")
    t.wait_for("gone", "not found")
    t.keys("down", "enter")
    t.settle()
    assert len(t.sandbox.panes()) == 1


def test_default_profile_opens_without_the_picker(start):
    t = start(config='default_profile = "other"\nprofiles_detected = true\n[[profiles]]\nname = "other"\ncommand = "/bin/dash"\n')
    t.prefix("v")
    t.sandbox.wait_panes(2)
    t.settle()
    t.run("echo shell-$0", shows="shell-/bin/dash")


def test_profile_environment_and_folder(start):
    t = start(config='profiles_detected = true\n[[profiles]]\nname = "set up"\ncommand = "/bin/bash"\ncwd = "/usr"\nenv = { COLOUR = "teal" }\n')
    t.prefix("shift+v")
    t.wait_for("set up")
    t.keys("enter")
    t.sandbox.wait_panes(2)
    t.settle()
    t.run("echo $COLOUR-$PWD", shows="teal-/usr")


def test_detect_adds_missing_profiles_and_keeps_the_rest(start):
    t = start(config=MISSING)
    t.sandbox.cli("profiles", "detect")
    config = t.sandbox.config.read_text()
    assert config.count('command = "/bin/bash"') == 1 and "/no/such/shell" in config and '"/bin/dash"' in config
