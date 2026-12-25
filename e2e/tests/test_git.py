"""The git pane and the diff pane (SPEC 6.2)."""
import pytest

from liska_e2e import wait_until


@pytest.fixture
def git(t, s):
    """The git pane, zoomed, with one changed file and one new file."""
    s.write("src/main.rs", 'fn main() {\n    println!("bye");\n}\n')
    s.write("new.txt", "new\n")
    s.cli("git", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("main.rs", "new.txt", "[Stage all]")
    if s.focused() == "w1:p1":
        t.prefix("l")
    t.prefix("z")
    t.wait_for("backspace discard")
    t.settle()


def state(s):
    return dict((line[3:], line[:2]) for line in s.git("status", "--short").splitlines())


def test_open_from_the_context_menu(t, s):
    s.write("docs.md", "changed\n")
    t.click(*t.spot("w1:p1"), button="right")
    t.wait_for("Open git here")
    t.click_text("Open git here")
    t.wait_for("Unstaged (1)", "docs.md")


def test_stage_and_unstage_a_clicked_file(t, s, git):
    t.click_text("new.txt")
    t.keys("s")
    wait_until(lambda: state(s) == {"new.txt": "A ", "src/main.rs": " M"}, lambda: state(s))
    t.wait_for("Staged (1)", "Staged 1 file")  # keys pressed while git works are dropped
    t.click_text("new.txt")
    t.keys("u")
    wait_until(lambda: state(s) == {"new.txt": "??", "src/main.rs": " M"}, lambda: state(s))


def test_stage_all_and_unstage_all(t, s, git):
    t.click_text("[Stage all]")
    wait_until(lambda: state(s) == {"new.txt": "A ", "src/main.rs": "M "}, lambda: state(s))
    t.wait_for("Staged 2 files")
    t.click_text("[Unstage all]")
    wait_until(lambda: state(s) == {"new.txt": "??", "src/main.rs": " M"}, lambda: state(s))


def text_while_git_writes(s, name):
    """A file's text, or nothing while git replaces it: git removes a file before writing it again."""
    try:
        return s.read(name)
    except FileNotFoundError:
        return ""


def test_discard_asks_first(t, s, git):
    t.click_text("main.rs")
    t.keys("backspace")
    t.wait_for("Revert changes to this file?")
    t.keys("esc")
    t.wait_gone("Revert changes to this file?")
    assert "bye" in s.read("src/main.rs")
    t.keys("backspace")
    t.wait_for("Revert changes to this file?")
    t.keys("enter")
    wait_until(lambda: "hi" in text_while_git_writes(s, "src/main.rs"), t.screen)


def test_commit(t, s, git):
    t.click_text("[Stage all]")
    t.wait_for("[Commit]")
    t.click_text("[Commit]")
    t.wait_for("Commit 2 files")
    t.type("from the browser")
    t.keys("tab", "enter")
    wait_until(lambda: "from the browser" in s.git("log", "--oneline"), t.screen)
    t.wait_for("Unstaged (0)", "Staged (0)")


def test_enter_opens_the_diff(t, s, git):
    t.click_text("main.rs")
    t.keys("enter")
    s.wait_panes(3)
    t.wait_for('-    println!("hi");', '+    println!("bye");')


def test_changes_appear_by_themselves(t, s, git):
    s.write("later.txt", "x\n")
    t.wait_for("later.txt", "Unstaged (3)")


def test_change_made_right_after_opening_appears(t, s):
    """The status is read before the folder is watched; what changes in between must not be lost."""
    s.write("docs.md", "changed\n")
    s.cli("git", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("docs.md")
    s.write("later.txt", "x\n")
    t.wait_for("later.txt", timeout=3)


def test_only_buttons_that_work_are_offered(t, git):
    t.wait_for("[Stage all]", "[Revert all]")
    for left_out in ("[Log]", "[Push]", "[Diff]", "[Stash"):
        assert not t.shows(left_out)


def test_commit_box_gets_the_whole_tab_in_a_narrow_pane(start):
    t = start(cols=120, rows=32)
    s = t.sandbox
    s.write("docs.md", "changed\n")
    s.git("add", "-A")
    s.cli("git", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("[Commit]")
    before = s.rects()
    t.click_text("[Commit]")
    t.wait_for("Z ×", "[ Commit ]", "[ Cancel ]")
    t.type("roomy")
    t.keys("tab", "enter")
    wait_until(lambda: "roomy" in s.git("log", "--oneline"), t.screen)
    t.wait_gone("Z ×")
    assert s.rects() == before
