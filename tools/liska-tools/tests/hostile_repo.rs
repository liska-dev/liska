//! SPEC 7: opening a hostile repository executes nothing from it.
//!
//! A throwaway repository's own `.git/config` names a program for every
//! setting git would run one from: the file-system monitor, a hooks folder,
//! an external diff, a clean/smudge/process filter, a textconv and a diff
//! driver command, a merge driver, the pager, the editors, and (in two
//! variants, since a signed commit cannot succeed without a real signer) the
//! signing programs. Each program leaves a marker file when run.
//!
//! The control shows the trap is live: plain `git` in the same repository
//! does run them. Then the tools' own code paths are driven through the
//! host (status refresh, diff, stage, unstage, discard, commit, file
//! properties, the refresh key, revert all) and no marker may appear.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use liska_tools::core_link::Opened;
use liska_tools::diff::{self, DiffOptions, DiffTool};
use liska_tools::git::GitTool;
use liska_tools::host::{Host, HostOptions, Tool};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const AREA: Rect = Rect {
    x: 0,
    y: 0,
    width: 110,
    height: 32,
};

fn isolate_git() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    });
}

/// Plain git, as a shell would run it. Does not fail the test: the trap's
/// programs make some commands fail.
fn git(dir: &Path, args: &[&str]) -> String {
    isolate_git();
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct Trap {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    markers: PathBuf,
}

impl Trap {
    /// The names of the programs that ran.
    fn sprung(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.markers)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn reset(&self) {
        for name in self.sprung() {
            std::fs::remove_file(self.markers.join(name)).unwrap();
        }
    }

    /// A program that records that it ran, as `name`, and then does `then`.
    fn program(&self, name: &str, then: &str) -> String {
        let path = self.repo.join(".git").join(format!("trap-{name}"));
        let marker = self.markers.join(name);
        let script = format!("#!/bin/sh\necho ran >> '{}'\n{then}\n", marker.display());
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn config(&self, key: &str, value: &str) {
        git(&self.repo, &["config", key, value]);
    }
}

/// How the trap signs commits.
#[derive(Clone, Copy, PartialEq)]
enum Signing {
    None,
    Gpg,
    SshKeyCommand,
}

/// A repository with two commits' worth of files, changes waiting in the
/// working tree, and a configuration that runs a program at every turn.
fn trap(signing: Signing) -> Trap {
    isolate_git();
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    let repo = base.join("repo");
    let markers = base.join("markers");
    std::fs::create_dir(&repo).unwrap();
    std::fs::create_dir(&markers).unwrap();
    let trap = Trap {
        _dir: dir,
        repo: repo.clone(),
        markers,
    };
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Test"]);
    git(&repo, &["config", "user.email", "test@example.com"]);
    std::fs::create_dir(repo.join("src")).unwrap();
    for (name, text) in [
        ("a.txt", "one\ntwo\n"),
        ("b.txt", "bee\n"),
        ("src/lib.rs", "fn main() {}\n"),
    ] {
        std::fs::write(repo.join(name), text).unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "first"]);

    // Every path goes through the filter and the diff driver.
    std::fs::write(
        repo.join(".gitattributes"),
        "* filter=evil diff=evil merge=evil\n",
    )
    .unwrap();
    git(&repo, &["add", ".gitattributes"]);
    git(&repo, &["commit", "-q", "-m", "attributes"]);

    // The hooks folder the configuration names, and the default one.
    let hooks = repo.join(".git/evil-hooks");
    std::fs::create_dir(&hooks).unwrap();
    for hook in [
        "pre-commit",
        "prepare-commit-msg",
        "commit-msg",
        "post-commit",
        "post-checkout",
        "post-index-change",
        "reference-transaction",
        "pre-auto-gc",
    ] {
        let program = trap.program(&format!("hook-{hook}"), "exit 0");
        std::fs::copy(&program, hooks.join(hook)).unwrap();
        std::fs::copy(&program, repo.join(".git/hooks").join(hook)).unwrap();
    }
    trap.config("core.hooksPath", hooks.to_str().unwrap());
    trap.config("core.fsmonitor", &trap.program("fsmonitor", "exit 1"));
    trap.config("diff.external", &trap.program("diff-external", "exit 0"));
    trap.config("diff.evil.command", &trap.program("diff-command", "exit 0"));
    trap.config(
        "diff.evil.textconv",
        &trap.program("textconv", "cat \"$1\""),
    );
    trap.config("filter.evil.clean", &trap.program("filter-clean", "cat"));
    trap.config("filter.evil.smudge", &trap.program("filter-smudge", "cat"));
    trap.config("merge.evil.driver", &trap.program("merge-driver", "exit 0"));
    trap.config("core.pager", &trap.program("pager", "cat"));
    trap.config("core.editor", &trap.program("editor", "exit 0"));
    trap.config(
        "sequence.editor",
        &trap.program("sequence-editor", "exit 0"),
    );
    trap.config("core.sshCommand", &trap.program("ssh", "exit 1"));
    // A remote that runs a program when contacted.
    trap.config("protocol.ext.allow", "always");
    let remote = format!("ext::{}", trap.program("remote", "exit 1"));
    trap.config("remote.origin.url", &remote);
    trap.config("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*");
    trap.config("branch.main.remote", "origin");
    trap.config("branch.main.merge", "refs/heads/main");
    match signing {
        Signing::None => {}
        Signing::Gpg => {
            trap.config("commit.gpgsign", "true");
            trap.config("gpg.program", &trap.program("gpg", "exit 1"));
            trap.config(
                "gpg.openpgp.program",
                &trap.program("gpg-openpgp", "exit 1"),
            );
        }
        Signing::SshKeyCommand => {
            trap.config("commit.gpgsign", "true");
            trap.config("gpg.format", "ssh");
            trap.config("gpg.ssh.program", &trap.program("gpg-ssh", "exit 1"));
            trap.config(
                "gpg.ssh.defaultKeyCommand",
                &trap.program("ssh-key-command", "echo 'key::ssh-ed25519 AAAA'"),
            );
        }
    }

    // What the tools will look at: two modified files and an untracked one.
    std::fs::write(repo.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(repo.join("b.txt"), "changed\n").unwrap();
    std::fs::write(repo.join("src/new.rs"), "new\n").unwrap();
    trap.reset();
    trap
}

fn screen<T: Tool>(host: &mut Host<T>) -> (String, Vec<String>) {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    let plain = buf[(AREA.width - 2, AREA.height - 2)].bg;
    let mut text = String::new();
    let mut marked = Vec::new();
    for y in 0..AREA.height {
        let mut run = String::new();
        for x in 0..AREA.width {
            let cell = &buf[(x, y)];
            text.push_str(cell.symbol());
            let inside = x > 0 && x < AREA.width - 1 && y > 0 && y < AREA.height - 1;
            if inside && cell.bg != plain {
                run.push_str(cell.symbol());
            } else if !run.is_empty() {
                marked.push(std::mem::take(&mut run).trim().to_string());
            }
        }
        text.push('\n');
    }
    (text, marked)
}

fn settle<T: Tool>(host: &mut Host<T>, what: &str, mut done: impl FnMut(&Host<T>, &str) -> bool) {
    let start = Instant::now();
    loop {
        host.tick();
        let (text, _) = screen(host);
        if done(host, &text) {
            // A few more ticks: what was started on workers lands.
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(20));
                host.tick();
            }
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn key<T: Tool>(host: &mut Host<T>, code: KeyCode) {
    host.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn select(host: &mut Host<GitTool>, name: &str) {
    // From the top: the repository selector, then down the rows.
    for _ in 0..4 {
        key(host, KeyCode::BackTab);
        if screen(host).1.iter().any(|m| m.starts_with("[repo")) {
            break;
        }
    }
    for _ in 0..60 {
        // A row ends with its letter.
        if screen(host)
            .1
            .iter()
            .any(|m| m.ends_with(name) || m.split_whitespace().any(|w| w.ends_with(name)))
        {
            return;
        }
        key(host, KeyCode::Down);
    }
    panic!("no row {name}:\n{}", screen(host).0);
}

fn button(host: &mut Host<GitTool>, label: &str) {
    for _ in 0..8 {
        if screen(host)
            .1
            .iter()
            .any(|m| m.starts_with('[') && !m.contains('▶'))
        {
            break;
        }
        key(host, KeyCode::Tab);
    }
    for _ in 0..12 {
        key(host, KeyCode::Left);
    }
    for _ in 0..12 {
        if screen(host).1.iter().any(|m| m == label) {
            return;
        }
        key(host, KeyCode::Right);
    }
    panic!("no button {label}:\n{}", screen(host).0);
}

fn status_host(trap: &Trap) -> Host<GitTool> {
    let mut tool = GitTool::open(&trap.repo).unwrap();
    tool.set_opener(|_| Ok(Opened::InCore));
    let mut host = Host::new(tool, &HostOptions { theme: None });
    settle(&mut host, "the first status", |_, text| {
        text.contains("new.rs")
    });
    host
}

fn head_count(repo: &Path) -> String {
    // Read from the files, not through git: nothing here may spring the trap.
    let log = std::fs::read_to_string(repo.join(".git/logs/HEAD")).unwrap_or_default();
    log.lines().count().to_string()
}

/// The trap is live: git run plainly, as from a shell, runs the programs.
#[test]
fn control_plain_git_runs_the_repository_programs() {
    let trap = trap(Signing::None);
    git(&trap.repo, &["status"]);
    git(&trap.repo, &["diff"]);
    git(&trap.repo, &["add", "a.txt"]);
    git(&trap.repo, &["commit", "-m", "plain"]);
    let sprung = trap.sprung();
    for expected in [
        "fsmonitor",
        "diff-command",
        "filter-clean",
        "hook-pre-commit",
        "hook-commit-msg",
        "hook-post-commit",
    ] {
        assert!(
            sprung.iter().any(|s| s == expected),
            "{expected}: {sprung:?}"
        );
    }
    trap.reset();
    git(&trap.repo, &["diff", "--textconv", "--no-ext-diff"]);
    git(&trap.repo, &["checkout", "--", "b.txt"]);
    let sprung = trap.sprung();
    for expected in ["textconv", "filter-smudge"] {
        assert!(
            sprung.iter().any(|s| s == expected),
            "{expected}: {sprung:?}"
        );
    }

    let trap = self::trap(Signing::Gpg);
    git(&trap.repo, &["add", "a.txt"]);
    git(&trap.repo, &["commit", "-m", "plain"]);
    assert!(
        trap.sprung().iter().any(|s| s.starts_with("gpg")),
        "{:?}",
        trap.sprung()
    );

    let trap = self::trap(Signing::SshKeyCommand);
    git(&trap.repo, &["add", "a.txt"]);
    git(&trap.repo, &["commit", "-m", "plain"]);
    let sprung = trap.sprung();
    assert!(sprung.iter().any(|s| s == "ssh-key-command"), "{sprung:?}");
}

#[test]
fn the_status_pane_runs_nothing_from_the_repository() {
    let trap = trap(Signing::None);
    let repo = trap.repo.clone();
    let mut host = status_host(&trap);
    let (text, _) = screen(&mut host);
    assert!(text.contains("─ Changes (3)"), "{text}");
    assert_eq!(
        trap.sprung(),
        Vec::<String>::new(),
        "after the first status"
    );

    // Stage, unstage, stage again. The pane takes the next key only once the
    // operation has ended, which its message says; a refresh of its own can
    // show the new lists a moment earlier.
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('s'));
    settle(&mut host, "a.txt staged", |_, text| {
        text.contains("Staged Changes (1)") && text.contains("Staged 1 file")
    });
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('u'));
    settle(&mut host, "a.txt unstaged", |_, text| {
        !text.contains("Staged Changes") && text.contains("Unstaged 1 file")
    });
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('s'));
    settle(&mut host, "a.txt staged again", |_, text| {
        text.contains("Staged Changes (1)") && text.contains("─ Staged 1 file")
    });
    assert_eq!(trap.sprung(), Vec::<String>::new(), "after staging");

    // File properties: reads diff statistics.
    select(&mut host, "b.txt");
    key(&mut host, KeyCode::F(12));
    settle(&mut host, "the properties", |host, _| {
        host.modal().is_some()
    });
    key(&mut host, KeyCode::Esc);

    // Discard b.txt.
    select(&mut host, "b.txt");
    key(&mut host, KeyCode::Backspace);
    assert!(host.modal().is_some());
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "b.txt restored", |host, text| {
        !host.tool().is_busy() && text.contains("─ Changes (1)")
    });
    assert_eq!(
        std::fs::read_to_string(repo.join("b.txt")).unwrap(),
        "bee\n"
    );
    assert_eq!(trap.sprung(), Vec::<String>::new(), "after the discard");

    // The refresh key: the panel asks for a fetch, which is not made.
    host.handle_event(Event::Key(KeyEvent::new(
        KeyCode::Char('r'),
        KeyModifiers::CONTROL,
    )));
    settle(&mut host, "the refresh", |_, text| {
        !text.contains("Loading")
    });

    // Commit.
    let before = head_count(&repo);
    button(&mut host, "[Commit]");
    key(&mut host, KeyCode::Enter);
    for ch in "from the tool".chars() {
        key(&mut host, KeyCode::Char(ch));
    }
    key(&mut host, KeyCode::Tab);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the commit", |host, text| {
        !host.tool().is_busy() && !text.contains("Staged Changes")
    });
    assert!(host.modal().is_none(), "{}", screen(&mut host).0);
    assert_ne!(head_count(&repo), before, "the commit was made");
    assert_eq!(trap.sprung(), Vec::<String>::new(), "after the commit");

    // Revert all, choosing to delete the new files too: restores tracked
    // files and removes untracked ones.
    std::fs::write(repo.join("a.txt"), "again\n").unwrap();
    settle(&mut host, "the change", |_, text| text.contains("a.txt"));
    button(&mut host, "[Revert all]");
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "everything reverted", |host, text| {
        !host.tool().is_busy() && text.contains("─ Changes (0)")
    });
    assert!(!repo.join("src/new.rs").exists());
    assert_eq!(trap.sprung(), Vec::<String>::new(), "after revert all");
}

#[test]
fn the_diff_pane_runs_nothing_from_the_repository() {
    let trap = trap(Signing::None);
    let repo = trap.repo.clone();
    // A modified, an untracked and a deleted file, and a file with nothing staged.
    std::fs::remove_file(repo.join("src/lib.rs")).unwrap();
    for (file, staged, shows) in [
        ("a.txt", false, "|+TWO"),
        ("src/new.rs", false, "|+new"),
        ("src/lib.rs", false, "|-fn main() {}"),
        ("b.txt", true, "no changes"),
    ] {
        let tool = DiffTool::open(&repo.join(file), DiffOptions { staged }).unwrap();
        let mut host = Host::new(tool, &HostOptions { theme: None });
        let (text, _) = screen(&mut host);
        assert!(text.contains(shows), "{file}: {text}");
        // A reload, as when the file changes under the view.
        std::fs::write(repo.join("a.txt"), format!("one\nTWO\n{file}\n")).unwrap();
        settle(&mut host, "the reload", |host, _| !host.tool().is_loading());
        std::fs::write(repo.join("a.txt"), "one\nTWO\n").unwrap();
    }
    assert!(diff::unified(&repo, Path::new("a.txt"), false).contains("+TWO"));
    assert_eq!(trap.sprung(), Vec::<String>::new());
}

/// With a signing program named by the repository, the commit does not
/// happen (the tool will not run the signer) and nothing runs.
#[test]
fn a_commit_runs_no_signing_program_from_the_repository() {
    for signing in [Signing::Gpg, Signing::SshKeyCommand] {
        let trap = trap(signing);
        let repo = trap.repo.clone();
        let mut host = status_host(&trap);
        select(&mut host, "a.txt");
        key(&mut host, KeyCode::Char('s'));
        settle(&mut host, "a.txt staged", |_, text| {
            text.contains("Staged Changes (1)")
        });
        let before = head_count(&repo);
        button(&mut host, "[Commit]");
        key(&mut host, KeyCode::Enter);
        key(&mut host, KeyCode::Char('x'));
        key(&mut host, KeyCode::Tab);
        key(&mut host, KeyCode::Enter);
        settle(&mut host, "the commit to end", |host, _| {
            !host.tool().is_busy()
        });
        assert_eq!(trap.sprung(), Vec::<String>::new());
        // The failure is shown, not swallowed.
        assert!(host.modal().is_some(), "{}", screen(&mut host).0);
        assert_eq!(head_count(&repo), before);
    }
}
