"""Servers from ~/.ssh/config in the shell list, and panes that work on a server."""
import shutil

import pytest

from liska_e2e import wait_until

# Stands in for ssh: says where it went and gives a prompt there.
STAND_IN = '#!/bin/bash\necho "connected to $*"\nexec env PS1="$1\\$ " bash --norc --noprofile -i\n'

CONFIG = """# servers
Host *
  ServerAliveInterval 30
Host web1
  User deploy
Host web-* "bad
Include conf.d/*.conf
"""


def servers(s, config=CONFIG, extra=None):
    ssh = s.home / ".ssh"
    (ssh / "conf.d").mkdir(parents=True, exist_ok=True)
    (ssh / "config").write_text(config)
    (ssh / "conf.d/db.conf").write_text(extra or "Host db\n")
    s.program("ssh", STAND_IN)


def tab_names(t):
    return t.lines()[0][28:]


def test_servers_follow_the_shells_and_open_connected(t, s):
    servers(s)
    t.prefix("shift+v")
    t.wait_for("web1 (ssh)", "db (ssh)", "ssh web1")
    assert not t.shows("web-*"), "patterns are no servers"
    t.type("ssh")
    t.wait_gone("/bin/bash")
    t.type(" db")
    t.keys("enter")
    t.wait_for("connected to db")
    s.wait_panes(2)
    t.settle()
    assert "db" in tab_names(t), "the tab is called after the server"
    assert any(pane["pane_id"] for pane in s.panes())


def test_a_host_added_later_shows_at_once(t, s):
    servers(s, config="Host web1\n")
    t.prefix("shift+v")
    t.wait_for("web1 (ssh)")
    assert not t.shows("late (ssh)")
    t.keys("esc")
    t.settle()
    (s.home / ".ssh/config").write_text("Host web1\nHost late\n")
    t.prefix("shift+v")
    t.wait_for("late (ssh)")


def test_servers_can_be_switched_off(start):
    t = start(config="\n[ssh]\nhosts = false\n")
    t.wait_for("$ ")
    servers(t.sandbox)
    t.prefix("shift+v")
    t.wait_for("new pane with profile")
    t.settle()
    assert not t.shows("(ssh)")


def test_commands_open_a_server_and_name_the_bad_line(t, s):
    servers(s)
    s.cli("tab", "create", "--ssh", "web1", "--focus")
    t.wait_for("connected to web1")
    t.settle()
    assert "web1" in tab_names(t)
    listed = s.run("profiles", "list")
    assert "web1 (ssh)\tssh web1" in listed.stdout and "db (ssh)\tssh db" in listed.stdout
    assert 'line 6: a quote is not closed' in listed.stderr
    checked = s.run("config", "check")
    assert checked.returncode == 1 and "a quote is not closed" in checked.stdout
    refused = s.run("tab", "create", "--ssh", "-oProxyCommand=touch /tmp/x")
    assert refused.returncode != 0 and "invalid_ssh_host" in refused.stdout + refused.stderr


@pytest.mark.skipif(shutil.which("ssh") is None, reason="no ssh client")
def test_an_ssh_typed_by_hand_names_the_pane_while_it_runs(t, s):
    # The real ssh, waiting on a local `sleep` instead of a network.
    t.type('/usr/bin/ssh -o "ProxyCommand=sleep 30" -p 2222 deploy@web1')
    t.keys("enter")
    wait_until(lambda: "deploy@web1" in tab_names(t), lambda: tab_names(t))
    t.prefix("f")
    t.wait_for("Not on deploy@web1", "Files and git show this computer")
    s.wait_panes(2)
    t.wait_for("~/proj")
    t.click_text("deploy@web1", nth=-1)
    t.settle()
    t.keys("ctrl+c")
    wait_until(lambda: "deploy@web1" not in tab_names(t), lambda: tab_names(t))
