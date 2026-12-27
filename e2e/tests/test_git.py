"""The git pane and the diff pane (SPEC 6.2)."""
import pytest

from liska_e2e import wait_until


@pytest.fixture
def git(t, s):
    """The git pane, zoomed, with one changed file and one new file."""
    s.write("src/main.rs", 'fn main() {\n    println!("bye");\n}\n')
    s.write("new.txt", "new\n")
    s.cli("git", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("main.rs", "new.txt", "[s Stage]")
    if s.focused() == "w1:p1":
        t.prefix("l")
    t.prefix("z")
    t.wait_for("[c Commit]")
    t.settle()


def state(s):
    return dict((line[3:], line[:2]) for line in s.git("status", "--short").splitlines())


def test_open_from_the_context_menu(t, s):
    s.write("docs.md", "changed\n")
    t.click(*t.spot("w1:p1"), button="right")
    t.wait_for("Open git here")
    t.click_text("Open git here")
    t.wait_for("─ Changes (1)", "docs.md")


def test_stage_and_unstage_a_clicked_file(t, s, git):
    t.click_text("new.txt")
    t.keys("s")
    wait_until(lambda: state(s) == {"new.txt": "A ", "src/main.rs": " M"}, lambda: state(s))
    t.wait_for("Staged Changes (1)", "Staged 1 file")  # keys pressed while git works are dropped
    t.click_text("new.txt")
    t.keys("u")
    wait_until(lambda: state(s) == {"new.txt": "??", "src/main.rs": " M"}, lambda: state(s))


def test_stage_all_and_unstage_all_with_the_lists_buttons(t, s, git):
    press_button(t, "[+] [×] ─")
    wait_until(lambda: state(s) == {"new.txt": "A ", "src/main.rs": "M "}, lambda: state(s))
    t.wait_for("Staged 2 files")
    press_button(t, "[−] ─")
    wait_until(lambda: state(s) == {"new.txt": "??", "src/main.rs": " M"}, lambda: state(s))


def press_button(t, text):
    """Click the button that `text` starts with, `[+]` of `[+] [×]`."""
    t.wait_for(text)
    x, y = t.find(text)[0]
    t.click(x + 1, y)


def text_while_git_writes(s, name):
    """A file's text, or nothing while git replaces it: git removes a file before writing it again."""
    try:
        return s.read(name)
    except FileNotFoundError:
        return ""


def test_discard_asks_first(t, s, git):
    t.click_text("main.rs")
    t.keys("backspace")
    t.wait_for("Discard the changes to src/main.rs?")
    t.keys("esc")
    t.wait_gone("Discard the changes to")
    assert "bye" in s.read("src/main.rs")
    t.keys("backspace")
    t.wait_for("Discard the changes to src/main.rs?")
    t.keys("enter")
    wait_until(lambda: "hi" in text_while_git_writes(s, "src/main.rs"), t.screen)


def test_commit(t, s, git):
    press_button(t, "[+] [×] ─")
    t.wait_for("Staged Changes (2)")
    t.click_text("[c Commit]")
    t.wait_for("[ctrl+enter Commit]")  # the message box at the top has the keyboard
    t.type("from the browser")
    t.keys("tab", "enter")
    wait_until(lambda: "from the browser" in s.git("log", "--oneline"), t.screen)
    t.wait_for("─ Changes (0)")
    t.wait_gone("Staged Changes")


def test_enter_opens_the_diff(t, s, git):
    t.click_text("main.rs")
    t.keys("enter")
    s.wait_panes(3)
    t.wait_for('-    println!("hi");', '+    println!("bye");')


def test_changes_appear_by_themselves(t, s, git):
    s.write("later.txt", "x\n")
    t.wait_for("later.txt", "─ Changes (3)")


def test_change_made_right_after_opening_appears(t, s):
    """The status is read before the folder is watched; what changes in between must not be lost."""
    s.write("docs.md", "changed\n")
    s.cli("git", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("docs.md")
    s.write("later.txt", "x\n")
    t.wait_for("later.txt", timeout=3)


def test_only_buttons_that_work_are_offered(t, git):
    t.wait_for("[s Stage]", "[m More]")
    for left_out in ("[Log]", "[Push]", "[Diff]", "[Stash"):
        assert not t.shows(left_out)


def test_commit_box_gets_the_whole_tab_in_a_narrow_pane(start):
    t = start(cols=120, rows=32)
    s = t.sandbox
    s.write("docs.md", "changed\n")
    s.git("add", "-A")
    s.cli("git", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("[c Commit]")
    before = s.rects()
    t.click_text("[c Commit]")
    t.wait_for("Z ×", "[ctrl+enter Commit]")
    t.type("roomy")
    t.keys("tab", "enter")
    wait_until(lambda: "roomy" in s.git("log", "--oneline"), t.screen)
    # The box keeps the keyboard after a commit; leaving it gives the tab back.
    t.keys("esc")
    t.wait_gone("Z ×")
    assert s.rects() == before


def test_a_right_click_on_a_file_opens_its_menu(t, s, git):
    t.click(*t.at("new.txt"), button="right")
    t.wait_for("Stage 1 file", "Add 1 to .gitignore", "Open changes")
    t.click_text("Add 1 to .gitignore")
    wait_until(lambda: "/new.txt" in text_while_git_writes(s, ".gitignore"), t.screen)
    t.wait_gone("new.txt  ")


def test_a_right_click_on_the_frame_is_still_liskas_menu(t, git):
    t.click(*t.at("─ git ─"), button="right")
    t.wait_for("Split right", "Zoom")
    t.keys("esc")


def test_ctrl_click_selects_and_the_bar_counts(t, s, git):
    # One click at a time: each is seen before the next is made, as a person's.
    for count, name in enumerate(("main.rs", "new.txt"), 1):
        t.page.keyboard.down("Control")
        t.click(*t.at(name))
        t.page.keyboard.up("Control")
        t.wait_for(f"{count} selected")
    t.wait_for("2 selected", "[s Stage 2]", "[i Ignore 1]")
    t.click_text("[s Stage 2]")
    wait_until(lambda: state(s) == {"new.txt": "A ", "src/main.rs": "M "}, lambda: state(s))


@pytest.fixture
def remote(s):
    """A bare repository beside the project as `origin`, with `main` pushed and followed."""
    bare = s.root / "remote.git"
    s.git("init", "-q", "--bare", "-b", "main", str(bare))
    s.git("remote", "add", "origin", str(bare))
    s.git("push", "-q", "-u", "origin", "main")
    return bare


def remote_head(s, bare):
    return s.git("--git-dir", str(bare), "rev-parse", "main").strip()


def test_p_then_u_pushes_and_the_sync_button_counts(t, s, remote, git):
    s.git("add", "-A")
    s.git("commit", "-qm", "second")
    t.wait_for("[Sync ↑1]", "[p Remote]")
    t.keys("p")
    t.wait_for("Push ↑", "Pull ↓")
    t.keys("u")
    t.wait_for("Pushed", "[Sync]")
    wait_until(lambda: remote_head(s, remote) == s.git("rev-parse", "HEAD").strip(), lambda: remote_head(s, remote))


def test_a_click_on_publish_pushes_a_new_branch(t, s, remote, git):
    s.git("checkout", "-q", "-b", "topic")
    t.wait_for("[Publish]")
    press_button(t, "[Publish]")
    t.wait_for("[Sync]")
    wait_until(lambda: "[origin/topic]" in s.git("branch", "-vv"), lambda: s.git("branch", "-vv"))


def test_b_switches_to_a_new_branch_of_the_name_typed(t, s, git):
    t.keys("b")
    t.type("topic")
    t.wait_for("+ Create branch topic")
    t.keys("enter")
    t.wait_for("(topic)")
    wait_until(lambda: s.git("branch", "--show-current").strip() == "topic", lambda: s.git("branch"))
    assert state(s) == {"new.txt": "??", "src/main.rs": " M"}  # the changes came along


def test_a_push_that_cannot_sign_in_runs_in_a_shell_pane(t, s, remote, git):
    s.git("remote", "set-url", "origin", "ssh://git@127.0.0.1:9/x.git")  # nothing listens there
    s.git("add", "-A")
    s.git("commit", "-qm", "second")
    t.wait_for("[Sync ↑1]")
    before = {pane["pane_id"] for pane in s.panes()}
    t.keys("p")
    t.wait_for("Push ↑")
    t.keys("u")
    t.wait_for("Push failed", "Run in a shell pane")
    t.click_text("Run in a shell pane")
    wait_until(lambda: len(s.panes()) == len(before) + 1, lambda: s.panes())
    new = next(pane["pane_id"] for pane in s.panes() if pane["pane_id"] not in before)
    wait_until(lambda: "git push" in str(s.cli("pane", "read", new)), lambda: s.cli("pane", "read", new))
