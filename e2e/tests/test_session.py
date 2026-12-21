"""Start, first run, detach, reattach, several clients, named sessions, restore (SPEC 4)."""
import os
import shutil

from liska_e2e import wait_until
from test_tabs import rename


def test_first_run_welcomes_and_writes_detected_profiles(start):
    t = start(first_run=True)
    t.wait_for("ctrl+b enters prefix mode", "continue")
    t.keys("enter")
    t.wait_for("agent integrations")
    t.keys("esc")
    t.wait_gone("agent integrations")
    config = t.sandbox.config.read_text()
    assert "profiles_detected = true" in config and 'command = "/bin/bash"' in config


def test_programs_survive_detach_and_reattach(start):
    t = start()
    t.run("sleep 300 & echo job-$((40+2))", shows="job-42")
    t.prefix("q")
    wait_until(t.closed, "the client did not exit")
    assert "status: running" in t.sandbox.cli("status")
    again = start(sandbox=t.sandbox)
    again.wait_for("job-42")
    again.run("jobs", shows="Running")


def test_two_clients_show_the_same_session(start):
    one = start()
    two = start(sandbox=one.sandbox, cols=110, rows=30)
    one.run("echo from-$((1))", shows="from-1")
    two.wait_for("from-1")
    two.run("echo from-$((1+1))", shows="from-2")
    one.wait_for("from-2")


def test_named_session_is_separate(start):
    t = start()
    t.run("echo main-$((1))", shows="main-1")
    other = start(sandbox=t.sandbox, args=["--session", "other"])
    other.wait_for("$ ")
    assert not other.shows("main-1")
    try:
        assert "other" in t.sandbox.run("session", "list").stdout
    finally:
        t.sandbox.cli("session", "stop", "other")


def test_window_resize_redraws(t, s):
    t.prefix("v")
    s.wait_panes(2)
    t.resize(100, 30)
    wait_until(lambda: sum(r["width"] for r in s.rects().values()) == 100 - 28, lambda: s.rects())
    t.settle()
    assert t.lines()[29][28] == "╰"


def test_narrow_window_still_works(t):
    t.resize(50, 20)
    t.settle()
    t.run("echo narrow-$((1))", shows="narrow-1")


def test_layout_tabs_and_tools_return_after_server_restart(start):
    t = start()
    s = t.sandbox
    t.prefix("v")
    s.wait_panes(2)
    s.cli("files", "--new-pane")
    t.wait_for("docs.md")
    t.prefix("c")
    wait_until(lambda: len(s.tabs()) == 2, "the second tab")
    rename(t, "second")
    t.prefix("1")
    before = s.rects()
    s.cli("server", "stop")
    wait_until(t.closed, "the client did not exit")
    assert not s.processes(), "programs left running after the server stopped"
    again = start(sandbox=s)
    again.wait_for("docs.md", "second")
    assert s.rects() == before


def test_restored_tools_come_from_the_liska_that_restores_them(start):
    """Installed to another folder while the old copy is still there: the saved session names the
    old copy's tools, the new Liska starts its own."""
    def install(sandbox, folder):
        (sandbox.root / folder).mkdir()
        shutil.copy(released[0], sandbox.root / folder / "liska")
        shutil.copy(released[1], sandbox.root / folder / "liska-tools")
        sandbox.binary = str(sandbox.root / folder / "liska")

    def tools(sandbox):
        programs = {os.readlink(f"/proc/{pid}/exe") for pid in sandbox.processes()}
        return {program for program in programs if program.endswith("liska-tools")}

    s = start(env={"LISKA_TOOLS_PATH": ""}).sandbox
    released = s.binary, s.tools
    s.cli("server", "stop")
    install(s, "old")
    t = start(sandbox=s)
    s.cli("files", "--new-pane")
    t.wait_for("docs.md")
    assert tools(s) == {str(s.root / "old/liska-tools")}
    s.cli("server", "stop")
    wait_until(t.closed, "the client did not exit")
    install(s, "new")
    start(sandbox=s).wait_for("docs.md")
    assert tools(s) == {str(s.root / "new/liska-tools")}


def three_workspaces(start):
    t = start()
    t.wait_for("$ ")
    for _ in range(2):
        t.sandbox.cli("workspace", "create")
    assert len(t.sandbox.workspaces()) == 3
    return t


def test_stop_and_forget_starts_without_the_old_windows(start):
    t = three_workspaces(start)
    s = t.sandbox
    said = s.cli("server", "stop", "--forget")
    wait_until(t.closed, "the client did not exit")
    kept = list((s.config.parent / "session-backups").glob("*.json"))
    assert len(kept) == 1 and str(kept[0].parent) in said, said
    again = start(sandbox=s)
    again.wait_for("$ ")
    assert len(s.workspaces()) == 1 and len(s.panes()) == 1
    # Stopped without the option, the windows of this start come back as ever.
    s.cli("workspace", "create")
    s.cli("server", "stop")
    wait_until(again.closed, "the client did not exit")
    start(sandbox=s)
    assert len(s.workspaces()) == 2


def test_stop_and_forget_works_from_a_window_that_closes_with_it(start):
    t = three_workspaces(start)
    s = t.sandbox
    t.run(f"{s.binary} server stop --forget")
    wait_until(t.closed, "the client did not exit")
    wait_until(lambda: not s.processes(), "programs left running after the server stopped")
    start(sandbox=s).wait_for("$ ")
    assert len(s.workspaces()) == 1


def test_a_stopped_liska_can_still_forget_its_windows(start):
    t = three_workspaces(start)
    s = t.sandbox
    s.cli("server", "stop")
    wait_until(t.closed, "the client did not exit")
    s.cli("server", "stop", "--forget")
    assert s.run("server", "stop", "--forgot").returncode == 2
    start(sandbox=s).wait_for("$ ")
    assert len(s.workspaces()) == 1
