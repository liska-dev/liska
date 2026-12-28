use std::{ffi::OsStr, process::Command};

/// Builds a subprocess whose stdio is controlled by the caller and which never opens a Windows console.
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    crate::platform::configure_background_command(&mut command);
    command
}

/// What every `git` Liska runs by itself, to look at a folder, starts with,
/// so that the folder's own configuration cannot make git start a program
/// (SPEC 7: "opening or browsing a folder must never execute code from it").
/// A repository marked as a partial clone makes even `rev-list` fetch a
/// commit it lacks, through `core.sshCommand` or a credential helper: no
/// transport is allowed, nothing is fetched, and nothing prompts.
pub(crate) const GIT_LOOK_ONLY: &[&str] = &[
    "--no-pager",
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "protocol.allow=never",
    "-c",
    "core.sshCommand=false",
];

/// `git` in `dir`, set up to look only: see [`GIT_LOOK_ONLY`].
pub(crate) fn git_look_only(dir: &std::path::Path) -> Command {
    let mut command = command("git");
    command
        .args(GIT_LOOK_ONLY)
        .arg("-C")
        .arg(dir)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    command
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    fn plain(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git runs")
    }

    /// A repository marked as a partial clone, whose upstream is a commit it
    /// lacks: git fetches it through `core.sshCommand`.
    #[test]
    fn looking_at_a_partial_clone_runs_nothing_it_names() {
        let temp = std::env::temp_dir().join(format!(
            "liska-look-only-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = temp.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let marker = temp.join("RAN");
        let script = temp.join("ssh.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .unwrap();
        plain(&repo, &["init", "-q", "-b", "main"]);
        plain(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        for (key, value) in [
            ("extensions.partialClone", "origin"),
            ("remote.origin.promisor", "true"),
            ("remote.origin.url", "ssh://nowhere.invalid/x"),
        ] {
            plain(&repo, &["config", key, value]);
        }
        let ssh = format!("sh '{}'", script.display());
        plain(&repo, &["config", "core.sshCommand", &ssh]);
        let head = String::from_utf8(plain(&repo, &["rev-parse", "HEAD"]).stdout).unwrap();
        let range = format!("{}...1111111111111111111111111111111111111111", head.trim());
        let count = ["rev-list", "--left-right", "--count", range.as_str()];

        plain(&repo, &count);
        assert!(
            std::fs::remove_file(&marker).is_ok(),
            "the control: plain git fetches through it"
        );

        let _ = git_look_only(&repo).args(count).output().unwrap();
        let ran = marker.exists();
        let _ = std::fs::remove_dir_all(&temp);
        assert!(!ran, "looking ran the repository's program");
    }
}
