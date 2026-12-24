"""Agent panes, with a stand-in for Claude Code (SPEC 4)."""
import re
from pathlib import Path

import pytest

from liska_e2e import wait_until
from test_panes import palette

STAND_IN = (Path(__file__).resolve().parent.parent / "stand_in_agent.py").read_text()


def status(s):
    agents = s.cli("agent", "list")["agents"]
    return agents[0]["agent_status"] if agents else None


@pytest.fixture
def agent(t, s):
    s.program("claude", STAND_IN)
    t.run("claude", shows="Thinking")
    wait_until(lambda: status(s) == "working", lambda: status(s), timeout=15)


def test_status_follows_the_agent(t, s, agent):
    t.wait_for("claude")
    assert min(x for x, _ in t.find("claude")) < 25, "not in the sidebar"
    t.keys("enter")
    wait_until(lambda: status(s) in ("idle", "done"), lambda: status(s), timeout=15)


def test_sidebar_click_and_actions_focus_the_agent(t, s, agent):
    t.prefix("v")
    s.wait_panes(2)
    wait_until(lambda: s.focused() == "w1:p2", "focus on the new pane")
    t.settle()
    t.click(*min(t.find("claude")))
    wait_until(lambda: s.focused() == "w1:p1", "the click focuses the agent")
    for action in ("Next agent", "Previous agent"):
        t.prefix("l")
        wait_until(lambda: s.focused() == "w1:p2", "focus right")
        palette(t, action)
        wait_until(lambda: s.focused() == "w1:p1", f"{action} focuses the agent")


def test_notification_shows_in_the_app(start):
    t = start(config='[ui.toast]\ndelivery = "liska"\n')
    t.sandbox.cli("notification", "show", "Hello there", "--body", "from a test")
    t.wait_for("Hello there", "from a test")


def test_integration_installs_and_uninstalls_its_hook(t, s):
    settings = s.home / ".claude/settings.json"
    settings.parent.mkdir()
    s.cli("integration", "install", "claude")
    assert "liska" in settings.read_text()
    assert "claude: current" in s.cli("integration", "status")
    s.cli("integration", "uninstall", "claude")
    assert "liska" not in settings.read_text()


def test_agents_stand_in_the_tree_with_a_circle_and_shells_without(t, s, agent):
    t.prefix("v")
    s.wait_panes(2)
    t.wait_for("│ ◐ claude               │", "│ > bash                 │")
    t.run("claude", shows="Thinking")
    wait_until(lambda: len(s.cli("agent", "list")["agents"]) == 2, "two agents", timeout=15)
    wait_until(lambda: len(t.find("│ ◐ claude               │")) == 2, t.screen)


def test_help_explains_the_circles_without_scrolling(t):
    t.prefix("?")
    t.wait_for("agents", "● ", "needs you", "◐ ", "working", "◉ ", "done, not looked at yet", "○ ", "idle")


def test_every_state_has_its_own_circle_and_no_word(t, s):
    for state, circle in (("working", "◐"), ("blocked", "●"), ("idle", "[○◉]")):
        s.cli("pane", "report-agent", "w1:p1", "--source", "test", "--agent", "codex", "--state", state)
        wait_until(lambda: re.search(f"│ {circle} codex {{16}}│", t.screen()), t.screen)


def test_old_symbols_setting_is_ignored(start):
    t = start(config='[ui]\nstatus_indicators = "symbols"\n')
    assert "unknown config" not in t.screen()
    t.sandbox.cli("pane", "report-agent", "w1:p1", "--source", "test", "--agent", "codex", "--state", "working")
    t.wait_for("│ ◐ codex")


def test_agent_in_another_workspace_waits_in_red_and_is_one_click_away(t, s):
    """It stands in the card of its workspace, and above all cards."""
    other = s.cli("workspace", "create", "--label", "burrow", "--no-focus")["workspace"]["workspace_id"]
    pane = next(p["pane_id"] for p in s.panes() if p["workspace_id"] == other)
    s.cli("pane", "report-agent", pane, "--source", "test", "--agent", "codex", "--state", "blocked")
    t.wait_for("● 1 needs you", "│ ● codex                │")
    t.settle()
    assert t.cell(*t.find("╭─ ▸ burrow ─")[0])["fg"] == "#f47a7a"
    for target in ("1 needs you", "codex"):
        t.click_text(target)
        wait_until(lambda: s.focused() == pane, lambda: s.focused())
        s.cli("workspace", "focus", "w1")
        wait_until(lambda: s.focused() == "w1:p1", lambda: s.focused())
        t.settle()
