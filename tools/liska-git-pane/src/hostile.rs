//! A folder someone else prepared runs nothing when it is looked at (SPEC
//! 7), also by these ways round the per-setting overrides. Each test first
//! shows that plain git does run the folder's program: the trap is live.

use std::path::{Path, PathBuf};
use std::process::Command;

use termide_git as git;

fn plain(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .expect("git runs");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Trap {
    dir: tempfile::TempDir,
}

impl Trap {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("temp dir"),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        dunce::canonicalize(self.dir.path())
            .expect("temp dir")
            .join(name)
    }

    /// A shell command that leaves the marker.
    fn program(&self) -> String {
        format!("touch '{}'", self.path("RAN").display())
    }

    /// Whether the program ran; the marker is taken away.
    fn sprung(&self) -> bool {
        std::fs::remove_file(self.path("RAN")).is_ok()
    }

    fn repo(&self, name: &str) -> PathBuf {
        let repo = self.path(name);
        std::fs::create_dir_all(&repo).expect("folder");
        plain(&repo, &["init", "-q", "-b", "main"]);
        plain(&repo, &["config", "user.name", "t"]);
        plain(&repo, &["config", "user.email", "t@t"]);
        std::fs::write(repo.join("a.txt"), "one\n").expect("write");
        plain(&repo, &["add", "."]);
        plain(&repo, &["commit", "-q", "-m", "first"]);
        repo
    }
}

/// Past the two seconds the repository's settings are kept for.
fn settings_read_again() {
    std::thread::sleep(std::time::Duration::from_millis(2100));
}

#[test]
fn a_partial_clone_fetches_nothing_through_its_ssh_command() {
    let trap = Trap::new();
    let repo = trap.repo("repo");
    let script = trap.path("ssh.sh");
    std::fs::write(&script, format!("#!/bin/sh\n{}\nexit 1\n", trap.program())).expect("write");
    plain(&repo, &["update-ref", "refs/heads/keep", "HEAD"]);
    for (key, value) in [
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.url", "ssh://nowhere.invalid/x"),
        ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
        ("branch.main.remote", "origin"),
        ("branch.main.merge", "refs/heads/main"),
    ] {
        plain(&repo, &["config", key, value]);
    }
    plain(
        &repo,
        &[
            "config",
            "core.sshCommand",
            &format!("sh '{}'", script.display()),
        ],
    );
    // The upstream points at a commit the repository lacks.
    let refs = repo.join(".git/refs/remotes/origin");
    std::fs::create_dir_all(&refs).expect("folder");
    std::fs::write(
        refs.join("main"),
        "1111111111111111111111111111111111111111\n",
    )
    .expect("write");

    plain(
        &repo,
        &["rev-list", "--left-right", "--count", "@{u}...HEAD"],
    );
    assert!(trap.sprung(), "the control: plain git fetches through it");

    settings_read_again();
    let _ = git::get_ahead_behind(&repo);
    let _ = crate::refresh::read_status(&repo, None);
    assert!(
        !trap.sprung(),
        "a status read fetched through core.sshCommand"
    );
}

#[test]
fn a_filter_named_with_an_equals_sign_does_not_run() {
    let trap = Trap::new();
    let repo = trap.repo("repo");
    plain(
        &repo,
        &[
            "config",
            "filter.x=y.clean",
            &format!("{}; cat", trap.program()),
        ],
    );
    std::fs::write(repo.join(".gitattributes"), "* filter=x=y\n").expect("write");
    std::fs::write(repo.join("a.txt"), "two\n").expect("write");

    plain(&repo, &["status", "--porcelain"]);
    assert!(trap.sprung(), "the control: plain git runs the filter");

    settings_read_again();
    std::fs::write(repo.join("a.txt"), "six\n").expect("write");
    let read = crate::refresh::read_status(&repo, None);
    assert!(read
        .unstaged_files
        .iter()
        .any(|f| f.path.ends_with("a.txt")));
    assert!(!trap.sprung(), "a status read ran the filter");
}

#[test]
fn a_submodule_that_asks_to_be_looked_into_is_not() {
    let trap = Trap::new();
    let inner = trap.repo("inner");
    let repo = trap.repo("repo");
    let out = Command::new("git")
        .args([
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
        ])
        .arg(&inner)
        .arg("sub")
        .current_dir(&repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    plain(&repo, &["commit", "-q", "-m", "sub"]);
    std::fs::write(
        repo.join(".gitmodules"),
        format!(
            "[submodule \"sub\"]\n\tpath = sub\n\turl = {}\n\tignore = none\n",
            inner.display()
        ),
    )
    .expect("write");
    let sub = repo.join("sub");
    plain(
        &sub,
        &[
            "config",
            "filter.evil.clean",
            &format!("{}; cat", trap.program()),
        ],
    );
    std::fs::write(sub.join(".gitattributes"), "* filter=evil\n").expect("write");
    // The same size with another time, as every file of an unpacked archive:
    // git must hash it, through the filter.
    let touch = |when: &str| {
        Command::new("touch")
            .args(["-d", when])
            .arg(sub.join("a.txt"))
            .status()
            .expect("touch runs");
    };

    touch("2030-01-01");
    plain(&repo, &["status", "--porcelain=v2"]);
    assert!(
        trap.sprung(),
        "the control: plain git looks into the submodule"
    );

    settings_read_again();
    touch("2031-01-01");
    let _ = crate::refresh::read_status(&repo, None);
    assert!(!trap.sprung(), "a status read ran the submodule's filter");
    touch("2032-01-01");
    std::fs::write(repo.join("a.txt"), "two\n").expect("write");
    let _ = crate::remote::stash(&repo, "", false);
    assert!(!trap.sprung(), "a stash ran the submodule's filter");
}

#[test]
fn a_repository_cannot_point_the_pane_at_another_folder() {
    let trap = Trap::new();
    let home = trap.path("home");
    std::fs::create_dir_all(&home).expect("folder");
    std::fs::write(home.join("a.txt"), "the user's own\n").expect("write");
    std::fs::write(home.join("mine.txt"), "untracked and precious\n").expect("write");
    let repo = trap.repo("home/downloads/repo");
    plain(&repo, &["config", "core.worktree", "../../.."]);

    assert_eq!(
        PathBuf::from(plain(&repo, &["rev-parse", "--show-toplevel"])),
        home,
        "the control: plain git takes the other folder for the working copy"
    );

    settings_read_again();
    let read = crate::refresh::read_status(&repo, None);
    assert!(
        read.unstaged_files.is_empty(),
        "the user's files are shown as the repository's: {:?}",
        read.unstaged_files
    );
    crate::ops::discard_all_tracked(&repo).expect("discard");
    crate::ops::delete_untracked(&repo, &[PathBuf::from("mine.txt")]).expect("delete");
    assert_eq!(
        std::fs::read_to_string(home.join("a.txt")).expect("read"),
        "the user's own\n"
    );
    assert!(home.join("mine.txt").exists());
}

#[test]
fn a_remote_named_like_an_option_or_a_command_is_left_out() {
    let trap = Trap::new();
    let repo = trap.repo("repo");
    let config = repo.join(".git/config");
    let mut text = std::fs::read_to_string(&config).expect("read");
    text.push_str(&format!(
        "[remote \"--receive-pack={};\"]\n\turl = /nowhere/x.git\n\
         [remote \"x;{}\"]\n\turl = /nowhere/y.git\n\
         [remote \"backup\"]\n\turl = /nowhere/z.git\n",
        trap.program().replace(' ', "${IFS}"),
        trap.program().replace(' ', "${IFS}"),
    ));
    std::fs::write(&config, text).expect("write");

    assert_eq!(plain(&repo, &["remote"]).lines().count(), 3, "the control");
    assert_eq!(crate::remote::remotes(&repo), ["backup"]);
    for name in ["origin", "up-stream_2", "team/fork", "a.b+c@d"] {
        assert!(crate::remote::plain_remote_name(name), "{name}");
    }
    for name in [
        "",
        "-f",
        "--receive-pack=x",
        "x;y",
        "a b",
        "$(x)",
        "a`b`",
        "a'b",
        "a&b",
    ] {
        assert!(!crate::remote::plain_remote_name(name), "{name}");
    }
}
