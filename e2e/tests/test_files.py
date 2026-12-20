"""The file manager (SPEC 6.2, 6.3)."""
import time
import zipfile

import pytest

from liska_e2e import wait_until


@pytest.fixture
def files(t, s):
    """The file manager, zoomed, with the project open."""
    t.prefix("f")
    s.wait_panes(2)
    t.wait_for("docs.md", "README.md")
    t.prefix("z")
    t.wait_for("f8 delete")
    t.settle()
    return s.focused()


def choose(t, name):
    """Put the cursor on an entry by key: "..", folders, then files, in order."""
    t.keys("home")
    row = t.at("..")[1]
    for _ in range(t.at(name)[1] - row):
        t.keys("down")
    wait_until(lambda: marked(t, name), lambda: f"the cursor on {name}\n{t.screen()}")


def marked(t, name):
    """Whether the cursor is on this row and not on the ones beside it."""
    found = t.find(name)
    if not found:  # the list is being redrawn
        return False
    x, y = found[0]
    return t.cell(x, y)["bg"] not in (t.cell(x, y - 1)["bg"], t.cell(x, y + 1)["bg"])


def answer(t, text, clear=0):
    for _ in range(clear):
        t.keys("backspace")
    t.type(text)
    t.keys("enter")


def test_opens_in_the_panes_folder(t, s):
    t.run("cd src && echo in-$((1))", shows="in-1")
    t.prefix("f")
    t.wait_for("main.rs", "~/proj/src")


def test_opens_from_the_context_menu(t, s):
    t.click(*t.spot(s.focused()), button="right")
    t.wait_for("Open files here")
    t.click_text("Open files here")
    t.wait_for("docs.md")


def test_click_selects_the_clicked_entry(t, files):
    t.click_text("README.md")
    wait_until(lambda: marked(t, "README.md"), t.screen, timeout=2)


def test_create_folder_and_file(t, s, files):
    t.keys("f7")
    t.wait_for("Create Directory")
    answer(t, "made")
    wait_until((s.project / "made").is_dir, t.screen)
    t.wait_for("/made")
    t.keys("ctrl+n")
    t.wait_for("Create File")
    answer(t, "fresh.txt")
    wait_until((s.project / "fresh.txt").is_file, t.screen)


def test_rename(t, s, files):
    choose(t, "docs.md")
    t.keys("f2")
    t.wait_for("Rename")
    answer(t, "renamed.md", clear=len("docs.md"))
    wait_until((s.project / "renamed.md").is_file, t.screen)
    assert not (s.project / "docs.md").exists()


def test_copy_and_move(t, s, files):
    choose(t, "docs.md")
    t.keys("f5")
    t.wait_for("Copy docs.md to:")
    answer(t, "src/")
    t.wait_for("Copied docs.md")  # keys pressed while it works are dropped
    assert (s.project / "src/docs.md").is_file() and (s.project / "docs.md").is_file()
    choose(t, "README.md")
    t.keys("f6")
    t.wait_for("Move README.md to:")
    answer(t, "src/")
    t.wait_for("Moved README.md")
    assert (s.project / "src/README.md").is_file() and not (s.project / "README.md").exists()


def test_copy_over_an_existing_file_asks(t, s, files):
    s.write("src/docs.md", "keep me\n")
    choose(t, "docs.md")
    t.keys("f5")
    t.wait_for("Copy docs.md to:")
    answer(t, "src/")
    t.wait_gone("Copy docs.md to:")
    t.settle()
    assert s.read("src/docs.md") == "keep me\n", "overwritten without asking"
    t.keys("esc")


def test_delete_asks_and_uses_the_trash(t, s, files):
    choose(t, "docs.md")
    t.keys("f8")
    t.wait_for("Move 'docs.md' to trash", "[ No ]")
    t.keys("esc")
    t.wait_gone("to trash")
    assert (s.project / "docs.md").is_file()
    t.keys("f8")
    t.wait_for("Move 'docs.md' to trash")
    t.keys("enter")
    wait_until(lambda: not (s.project / "docs.md").exists(), t.screen)
    assert list(s.root.rglob("Trash/files/docs.md")), "not in the trash"


def test_new_files_appear_by_themselves(t, s, files):
    s.write("arrived.txt", "x\n")
    t.wait_for("arrived.txt")


def test_file_created_right_after_opening_appears(t, s):
    """The folder is listed before it is watched; what changes in between must not be lost."""
    t.prefix("f")
    t.wait_for("docs.md")
    s.write("arrived.txt", "x\n")
    t.wait_for("arrived.txt", timeout=3)


@pytest.mark.parametrize("tool", ["files", "git", "edit"])
def test_a_quiet_project_is_left_alone(t, s, tool):
    """Looking must not write to the repository: the tool would see its own change and look again, for ever."""
    log = s.root / "git.log"
    log.touch()
    s.program("git", f'#!/bin/sh\necho "$*" >> {log}\nexec /usr/bin/git "$@"\n')
    s.write("docs.md", "# Changed\n")
    s.cli(tool, "--new-pane", s.project / "docs.md" if tool == "edit" else s.project)
    s.wait_panes(2)
    wait_until(lambda: log.read_text(), "the tool asks git")
    t.settle(quiet=1.5, timeout=5)
    before, index = log.read_text(), (s.project / ".git/index").stat().st_mtime_ns
    time.sleep(2)  # nothing to wait for: the point is that nothing happens
    assert log.read_text() == before
    assert (s.project / ".git/index").stat().st_mtime_ns == index


def test_shows_git_marks(t, s, files):
    x, y = t.find("docs.md")[0]
    clean = t.cell(x, y), t.cell(x - 2, y)
    s.write("docs.md", "changed\n")
    wait_until(lambda: (t.cell(x, y), t.cell(x - 2, y)) != clean, "docs.md is marked as changed")


def test_browses_into_an_archive(start):
    t = start()
    with zipfile.ZipFile(t.sandbox.project / "pack.zip", "w") as pack:
        pack.writestr("inside.txt", "zipped text\n")
    t.prefix("f")
    t.wait_for("pack.zip")
    choose(t, "pack.zip")
    t.keys("enter")
    t.wait_for("inside.txt")


def test_enter_opens_beside_it_and_reuses_that_pane(t, s):
    t.prefix("f")
    t.wait_for("docs.md")
    manager = s.focused()
    choose(t, "docs.md")
    t.keys("enter")
    s.wait_panes(3)
    t.wait_for("Reached by a link")
    opened = ({p["pane_id"] for p in s.panes()} - {"w1:p1", manager}).pop()
    rects = s.rects()
    assert rects[manager]["width"] >= 32 and rects[opened]["width"] >= 40, rects
    s.cli("open", "--from-pane", manager, "--kind", "preview", s.project / "README.md")
    wait_until(lambda: "Sample Heading" in s.text(opened), lambda: s.text(opened))
    assert len(s.panes()) == 3


def test_preview_renders_markdown(t, s):
    t.prefix("f")
    t.wait_for("docs.md")
    choose(t, "docs.md")
    t.keys("f3")
    s.wait_panes(3)
    t.wait_for("# Other Page", "Reached by a link.")


def test_quit_closes_only_its_pane(t, s, files):
    t.keys("q")
    s.wait_panes(1)
    t.wait_gone("docs.md")
    t.settle()
    t.run("echo alive-$((1))", shows="alive-1")


def test_keeps_room_for_names_in_a_small_window(start):
    """SPEC 6.3: names that start alike can be told apart after a file is opened."""
    t = start(cols=120, rows=32)
    s = t.sandbox
    for month in ("january", "february"):
        s.write(f"report-{month}.txt", "x\n")
    t.prefix("f")
    t.wait_for("report-january.txt")
    choose(t, "report-january.txt")
    t.keys("enter")
    s.wait_panes(3)
    t.wait_for("report-january.txt", "report-february.txt")
    assert min(r["width"] for r in s.rects().values()) >= 20, s.rects()
