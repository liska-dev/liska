"""Servers from ~/.ssh/config in the shell list, and panes that work on a server."""
import getpass
import os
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


# Connects, then ends as ssh does: `drop` loses the connection (255), `bye` leaves (0).
# Every start is counted in ~/ssh-starts.
DROPPING = '''#!/bin/bash
echo started >> "$HOME/ssh-starts"
echo "connected to $1"
while read -r line; do
  [ "$line" = drop ] && exit 255
  [ "$line" = bye ] && exit 0
  echo "remote: $line"
done
'''


def starts(s):
    path = s.home / "ssh-starts"
    return len(path.read_text().splitlines()) if path.exists() else 0


def open_server(t, s, host="web1"):
    (s.home / ".ssh").mkdir(exist_ok=True)
    (s.home / ".ssh/config").write_text(f"Host {host}\n")
    s.program("ssh", DROPPING)
    t.prefix("shift+v")
    t.wait_for(f"{host} (ssh)")
    t.type(host)
    t.keys("enter")
    t.wait_for(f"connected to {host}")
    s.wait_panes(2)
    t.settle()


def test_a_lost_connection_waits_for_enter_and_connects_again(t, s):
    open_server(t, s)
    t.type("drop")
    t.keys("enter")
    t.wait_for("Connection to web1 closed. Press enter to connect again")
    t.wait_for("not connected")
    assert len(s.panes()) == 2, "the pane stays"
    assert starts(s) == 1, "no retry by itself"
    t.keys("enter")
    wait_until(lambda: starts(s) == 2, lambda: t.screen())
    t.wait_gone("not connected")
    t.type("bye")
    t.keys("enter")
    s.wait_panes(1)


def test_server_panes_wait_for_enter_after_a_restart(start):
    t = start()
    t.wait_for("$ ")
    s = t.sandbox
    open_server(t, s)
    s.cli("server", "stop")
    wait_until(t.closed, "the client did not exit")
    again = start(sandbox=s)
    again.wait_for("web1: press enter to connect", "not connected")
    assert starts(s) == 1, "it did not connect by itself"
    again.click_text("web1: press enter")
    again.keys("enter")
    wait_until(lambda: starts(s) == 2, lambda: again.screen())
    again.wait_for("connected to web1")
    again.wait_gone("not connected")


@pytest.mark.skipif(
    not os.environ.get("LISKA_TEST_SSH_PORT"),
    reason="needs a real SSH server: LISKA_TEST_SSH_PORT and LISKA_TEST_SSH_KEY (set up in CI)",
)
def test_a_real_server_drops_and_comes_back(t, s):
    ssh = s.home / ".ssh"
    ssh.mkdir(exist_ok=True)
    (ssh / "config").write_text(
        "Host realbox\n"
        "  HostName 127.0.0.1\n"
        f"  Port {os.environ['LISKA_TEST_SSH_PORT']}\n"
        f"  User {getpass.getuser()}\n"
        f"  IdentityFile {os.environ['LISKA_TEST_SSH_KEY']}\n"
        "  StrictHostKeyChecking no\n"
        "  UserKnownHostsFile /dev/null\n"
        "  LogLevel ERROR\n"
    )
    # ssh reads the config of the account's home, not of $HOME: name the sandbox's.
    s.program("ssh", '#!/bin/sh\nexec /usr/bin/ssh -F "$HOME/.ssh/config" "$@"\n')
    t.prefix("shift+v")
    t.wait_for("realbox (ssh)")
    t.type("realbox")
    t.keys("enter")
    s.wait_panes(2)
    t.settle()
    t.run("echo on-the-server-$((40+2))", shows="on-the-server-42")
    assert "realbox" in tab_names(t)
    # ssh's own escape: a new line, then ~. ends the connection with 255.
    t.keys("enter")
    t.type("~.")
    t.wait_for("Connection to realbox closed. Press enter to connect again")
    t.wait_for("not connected")
    t.keys("enter")
    t.wait_gone("not connected")
    t.run("echo back-again-$((40+3))", shows="back-again-43")
    t.run("exit")
    s.wait_panes(1)
