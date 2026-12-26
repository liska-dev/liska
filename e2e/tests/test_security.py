"""What must not happen (SPEC 5 and 7)."""
import base64
import stat

import pytest

from liska_e2e import wait_until


@pytest.mark.parametrize("args", [["update"], ["--remote", "host"], ["plugin", "list"]])
def test_removed_features_stay_removed(t, s, args):
    done = s.run(*args, timeout=10)
    assert done.returncode != 0 and "unknown" in done.stderr + done.stdout


def private(path):
    return not path.lstat().st_mode & (stat.S_IRWXG | stat.S_IRWXO)


def test_sockets_are_private(s):
    sockets = [p for p in s.root.rglob("*.sock")]
    assert sockets and all(map(private, sockets))


def test_session_state_and_logs_are_private(t, s):
    t.prefix("v")
    s.wait_panes(2)
    s.cli("server", "stop")
    wait_until(t.closed, "the client did not exit")
    files = [p for p in s.config.parent.rglob("*") if p.suffix in (".log", ".json")]
    assert {"session.json", "liska-server.log"} <= {p.name for p in files}
    assert [p.name for p in files if not private(p)] == []


def test_typed_text_is_not_logged(t, s):
    t.run("echo s3cret-typed-text", shows="s3cret-typed-text")
    assert not [name for name, text in s.logs().items() if "s3cret-typed-text" in text]


def test_hostile_repository_runs_nothing(t, s):
    """Every program a repository can name, opened in every tool, and a commit."""
    trap = s.program("trap", f"#!/bin/sh\ntouch {s.root}/sprung\ncat\n")
    for key in ("core.fsmonitor", "core.pager", "core.editor", "diff.external", "core.sshCommand", "diff.evil.command", "diff.evil.textconv",
                "filter.evil.clean", "filter.evil.smudge", "gpg.program"):
        s.git("config", key, str(trap))
    s.git("config", "core.hooksPath", str(s.root / "hooks"))
    (s.root / "hooks").mkdir()
    for folder in (s.root / "hooks", s.project / ".git/hooks"):
        for hook in ("pre-commit", "commit-msg", "post-commit", "post-index-change", "prepare-commit-msg"):
            (folder / hook).write_text(trap.read_text())
            (folder / hook).chmod(0o755)
    s.write(".gitattributes", "*.md diff=evil\n")
    s.write("docs.md", "changed\n")
    s.cli("files", "--new-pane", "--from-pane", "w1:p1")
    t.wait_for("docs.md")
    s.cli("edit", "--new-pane", "--from-pane", "w1:p1", s.project / "docs.md")
    s.cli("diff", "--new-pane", "--from-pane", "w1:p1", s.project / "docs.md")
    s.wait_panes(4)
    t.wait_for("@@")  # the diff is drawn
    t.prefix("c")
    wait_until(lambda: len(s.tabs()) == 2, "a second tab")
    t.settle()
    s.cli("git", "--new-pane", "--from-pane", s.focused())
    # The list's own button stages all of it.
    t.wait_for("[+] [×] ─")
    x, y = t.find("[+] [×] ─")[0]
    t.click(x + 1, y)
    t.wait_for("Staged Changes")
    t.click_text("[c Commit]")
    t.wait_for("[ctrl+enter Commit]")
    t.type("trapped")
    t.keys("tab", "enter")
    t.wait_for("─ Changes (0)")
    t.wait_gone("Staged Changes")
    assert "trapped" in (s.project / ".git/logs/HEAD").read_text()
    assert not (s.root / "sprung").exists(), "a program named by the repository ran"


def test_images_are_not_loaded_from_files(t, s):
    """A kitty "temporary file" image makes the terminal delete the file it reads."""
    target = s.home / "tty-graphics-protocol-secret"
    target.write_bytes(b"\0" * 12)
    name = base64.b64encode(str(target).encode()).decode()
    s.program("image", f"#!/bin/sh\nprintf '\\033_Ga=T,f=24,s=2,v=2,t=t;{name}\\033\\\\'\necho sent-$((40+2))\n")
    t.run("image", shows="sent-42")
    t.settle()
    assert target.exists()
