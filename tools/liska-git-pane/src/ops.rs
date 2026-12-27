//! Liska's own git commands for the pane. They run as termide's do: through
//! `hardened_git`, so a repository's configuration cannot make them run a
//! program (SPEC 7).

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use termide_git as git;

/// The folders git calls wholly new: nothing under them is tracked. The pane
/// shows each as one folded line.
pub fn untracked_dirs(dir: &Path) -> HashSet<PathBuf> {
    let args = [
        "ls-files",
        "--others",
        "--exclude-standard",
        "--directory",
        "--no-empty-directory",
        "-z",
    ];
    git::git_command_stdout_bytes(dir, &args)
        .map(|out| {
            git::nul_fields(&out)
                .filter_map(|field| field.strip_suffix(b"/").map(git::path_from_git_bytes))
                .collect()
        })
        .unwrap_or_default()
}

/// The files changed in the working copy and not staged, as termide's
/// `get_unstaged_files` lists them, without the new files: one git command,
/// so that the status read can run it beside [`new_files`].
pub fn changed_files(dir: &Path) -> Vec<git::UnstagedFile> {
    git::git_command_stdout_bytes(dir, &["diff", "--name-status", "-z"])
        .map(|out| parse_name_status(&out))
        .unwrap_or_default()
        .into_iter()
        .map(|(status, path)| git::UnstagedFile {
            path,
            status,
            untracked: false,
        })
        .collect()
}

/// The new files git does not track, as termide's `get_unstaged_files`
/// lists them.
pub fn new_files(dir: &Path) -> Vec<git::UnstagedFile> {
    git::git_command_stdout_bytes(dir, &["ls-files", "--others", "--exclude-standard", "-z"])
        .map(|out| {
            git::nul_fields(&out)
                .map(|path| git::UnstagedFile {
                    path: git::path_from_git_bytes(path),
                    status: '?',
                    untracked: true,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `git diff --name-status -z`: a status field, then one path, or two
/// (source, destination) for a rename or a copy, listed under its
/// destination. As termide parses it.
fn parse_name_status(out: &[u8]) -> Vec<(char, PathBuf)> {
    let mut fields = git::nul_fields(out);
    let mut result = Vec::new();
    while let Some(status) = fields.next() {
        let Some(&code) = status.first() else {
            continue;
        };
        let mut path = fields.next();
        if matches!(code, b'R' | b'C') {
            path = fields.next();
        }
        if let Some(path) = path {
            result.push((char::from(code), git::path_from_git_bytes(path)));
        }
    }
    result
}

/// Throw away the changes to files git knows. A staged file is unstaged and
/// restored from the last commit; a staged new file (`A`) is only unstaged,
/// and stays as a new file: git has nothing to restore it from, and deleting
/// it is for [`delete_untracked`], after its own warning. `staged` holds
/// each path with its status letter.
pub fn discard_tracked(
    dir: &Path,
    staged: &[(PathBuf, char)],
    unstaged: &[PathBuf],
) -> Result<(), String> {
    let added: Vec<PathBuf> = staged
        .iter()
        .filter(|(_, status)| *status == 'A')
        .map(|(path, _)| path.clone())
        .collect();
    git::unstage_files(dir, &added)?;
    for (path, status) in staged {
        if *status != 'A' {
            git::revert_staged_file(dir, path)?;
        }
    }
    let unstaged: Vec<&PathBuf> = unstaged
        .iter()
        .filter(|path| !staged.iter().any(|(s, _)| s == *path))
        .collect();
    if unstaged.is_empty() {
        return Ok(());
    }
    let specs: Vec<String> = unstaged.iter().map(|p| git::literal_pathspec(p)).collect();
    let mut args = vec!["checkout", "--"];
    args.extend(specs.iter().map(String::as_str));
    git::run_git_with_stderr(dir, &args, "Discard")
}

/// Every change to files git knows thrown away; new files stay. Unlike
/// termide's "revert all", this runs no `git clean`.
pub fn discard_all_tracked(dir: &Path) -> Result<(), String> {
    // Without a first commit there is nothing to restore; unstaging is all.
    if git::git_command_stdout_bytes(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_none() {
        return git::run_git_with_stderr(
            dir,
            &["rm", "-r", "-q", "--cached", "--", "."],
            "Discard",
        );
    }
    git::run_git_with_stderr(dir, &["reset", "-q", "HEAD", "--", "."], "Discard")?;
    git::run_git_with_stderr(dir, &["checkout", "--", "."], "Discard")
}

/// Delete new files and folders git does not track: the ones named, and
/// nothing else. `git clean` leaves ignored files and a repository nested in
/// a folder alone.
pub fn delete_untracked(dir: &Path, paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    let specs: Vec<String> = paths.iter().map(|p| git::literal_pathspec(p)).collect();
    let mut args = vec!["clean", "-f", "-d", "-q", "--"];
    args.extend(specs.iter().map(String::as_str));
    git::run_git_with_stderr(dir, &args, "Delete")
}

/// Add lines to the `.gitignore` at the top of the working copy `dir`, one
/// for each path: `/path` for a file, `/path/` for a folder, anchored so
/// that only that one is meant. Lines already there are not added again.
pub fn add_to_gitignore(
    dir: &Path,
    files: &[PathBuf],
    folders: &[PathBuf],
) -> Result<usize, String> {
    let path = dir.join(".gitignore");
    let old = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let have: HashSet<&str> = old.lines().map(str::trim).collect();
    let pattern = |p: &Path, folder: bool| {
        let text = p.to_string_lossy().replace('\\', "/");
        format!("/{text}{}", if folder { "/" } else { "" })
    };
    let new: Vec<String> = folders
        .iter()
        .map(|p| pattern(p, true))
        .chain(files.iter().map(|p| pattern(p, false)))
        .filter(|line| !have.contains(line.as_str()))
        .collect();
    if new.is_empty() {
        return Ok(0);
    }
    let mut text = String::new();
    if !old.is_empty() && !old.ends_with('\n') {
        text.push('\n');
    }
    for line in &new {
        text.push_str(line);
        text.push('\n');
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(new.len())
}

/// The upstream branch that holds the last commit already, as git names it
/// (`origin/main`); `None` when there is no upstream or it does not.
pub fn upstream_holding_head(dir: &Path) -> Option<String> {
    let name = git::git_command_stdout_bytes(
        dir,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )?;
    let name = String::from_utf8_lossy(&name).trim().to_string();
    git::git_command_stdout_bytes(dir, &["merge-base", "--is-ancestor", "HEAD", "@{u}"])?;
    (!name.is_empty()).then_some(name)
}

/// Amend the last commit with what is staged: with `message`, or keeping its
/// own. Answers the new commit's short hash, or git's own words.
pub fn amend(dir: &Path, message: Option<&str>) -> Result<String, String> {
    let mut args = vec!["commit", "--amend"];
    match message {
        Some(text) => args.extend(["-m", text]),
        None => args.push("--no-edit"),
    }
    let output = git::hardened_git(dir, &args)
        .output()
        .map_err(|e| format!("Failed to run git commit: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let text = if stderr.trim().is_empty() {
            stdout
        } else {
            stderr
        };
        return Err(text.trim().to_string());
    }
    git::git_command_stdout_bytes(dir, &["rev-parse", "--short", "HEAD"])
        .map(|hash| String::from_utf8_lossy(&hash).trim().to_string())
        .ok_or_else(|| "the new commit cannot be found".to_string())
}

/// The messages of the last `count` commits, the newest first.
pub fn recent_messages(dir: &Path, count: usize) -> Vec<String> {
    let count = format!("-n{count}");
    git::git_command_stdout_bytes(dir, &["log", &count, "--format=%B%x00"])
        .map(|out| {
            String::from_utf8_lossy(&out)
                .split('\0')
                .map(|message| message.trim().to_string())
                .filter(|message| !message.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        // The pane's own commands run without the test's environment: the
        // repository names who commits, for a machine with no identity.
        git(dir.path(), &["config", "user.name", "t"]);
        git(dir.path(), &["config", "user.email", "t@t"]);
        std::fs::write(dir.path().join("kept.txt"), "one\n").unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "a\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "first"]);
        dir
    }

    fn status(dir: &Path) -> String {
        git(dir, &["status", "--porcelain", "--untracked-files=all"])
    }

    #[test]
    fn name_status_lists_renames_under_their_destination() {
        let out = b"M\0src/a.rs\0R087\0old name.rs\0new\tname.rs\0C100\0x\0y\0D\0gone\0";
        assert_eq!(
            parse_name_status(out),
            [
                ('M', PathBuf::from("src/a.rs")),
                ('R', PathBuf::from("new\tname.rs")),
                ('C', PathBuf::from("y")),
                ('D', PathBuf::from("gone")),
            ]
        );
    }

    #[test]
    fn changed_and_new_files_are_what_termide_lists() {
        let dir = repo();
        let d = dir.path();
        std::fs::write(d.join("kept.txt"), "changed\n").unwrap();
        std::fs::write(d.join("fresh.txt"), "new\n").unwrap();
        let mut ours: Vec<(PathBuf, char, bool)> = changed_files(d)
            .into_iter()
            .chain(new_files(d))
            .map(|f| (f.path, f.status, f.untracked))
            .collect();
        let mut theirs: Vec<(PathBuf, char, bool)> = git::get_unstaged_files(d)
            .into_iter()
            .map(|f| (f.path, f.status, f.untracked))
            .collect();
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs);
        assert_eq!(ours.len(), 2);
    }

    #[test]
    fn wholly_new_folders_are_named_and_others_are_not() {
        let dir = repo();
        let d = dir.path();
        std::fs::create_dir_all(d.join(".claude/skills")).unwrap();
        std::fs::write(d.join(".claude/skills/a.md"), "").unwrap();
        std::fs::write(d.join("src/new.rs"), "").unwrap();
        std::fs::create_dir(d.join("empty")).unwrap();
        let dirs = untracked_dirs(d);
        assert_eq!(dirs, HashSet::from([PathBuf::from(".claude")]));
    }

    #[test]
    fn discarding_restores_known_files_and_keeps_new_ones() {
        let dir = repo();
        let d = dir.path();
        std::fs::write(d.join("kept.txt"), "changed\n").unwrap();
        std::fs::write(d.join("src/a.rs"), "staged change\n").unwrap();
        std::fs::write(d.join("added.txt"), "new\n").unwrap();
        git(d, &["add", "src/a.rs", "added.txt"]);
        discard_tracked(
            d,
            &[("src/a.rs".into(), 'M'), ("added.txt".into(), 'A')],
            &["kept.txt".into()],
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(d.join("kept.txt")).unwrap(),
            "one\n"
        );
        assert_eq!(std::fs::read_to_string(d.join("src/a.rs")).unwrap(), "a\n");
        assert_eq!(status(d), "?? added.txt\n", "the new file stays, unstaged");
    }

    #[test]
    fn discard_all_keeps_new_files() {
        let dir = repo();
        let d = dir.path();
        std::fs::write(d.join("kept.txt"), "changed\n").unwrap();
        std::fs::write(d.join("staged.txt"), "new\n").unwrap();
        git(d, &["add", "staged.txt"]);
        std::fs::write(d.join("loose.txt"), "new\n").unwrap();
        discard_all_tracked(d).unwrap();
        assert_eq!(status(d), "?? loose.txt\n?? staged.txt\n");
    }

    #[test]
    fn discard_all_without_a_first_commit_unstages() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        git(d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(d, &["add", "a.txt"]);
        discard_all_tracked(d).unwrap();
        assert_eq!(status(d), "?? a.txt\n");
        assert!(d.join("a.txt").exists());
    }

    #[test]
    fn only_the_named_new_files_are_deleted() {
        let dir = repo();
        let d = dir.path();
        std::fs::write(d.join("gone.txt"), "").unwrap();
        std::fs::write(d.join("stays.txt"), "").unwrap();
        std::fs::create_dir_all(d.join("new/deep")).unwrap();
        std::fs::write(d.join("new/deep/x"), "").unwrap();
        std::fs::write(d.join(".gitignore"), "ignored.log\n").unwrap();
        std::fs::write(d.join("ignored.log"), "").unwrap();
        delete_untracked(d, &["gone.txt".into(), "new".into(), "ignored.log".into()]).unwrap();
        assert!(!d.join("gone.txt").exists() && !d.join("new").exists());
        assert!(d.join("stays.txt").exists(), "not named");
        assert!(
            d.join("ignored.log").exists(),
            "ignored files are left alone"
        );
    }

    #[test]
    fn amend_keeps_or_replaces_the_message() {
        let dir = repo();
        let d = dir.path();
        std::fs::write(d.join("kept.txt"), "more\n").unwrap();
        git(d, &["add", "kept.txt"]);
        amend(d, None).unwrap();
        assert_eq!(
            recent_messages(d, 5),
            ["first"],
            "one commit, its message kept"
        );
        assert_eq!(status(d), "");
        amend(d, Some("better words")).unwrap();
        assert_eq!(recent_messages(d, 5), ["better words"]);
    }

    #[test]
    fn a_commit_on_its_upstream_is_known_as_pushed() {
        let dir = repo();
        let d = dir.path();
        assert_eq!(upstream_holding_head(d), None, "no upstream");
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare"]);
        let url = remote.path().to_string_lossy().into_owned();
        git(d, &["remote", "add", "origin", &url]);
        git(d, &["push", "-q", "-u", "origin", "main"]);
        assert_eq!(upstream_holding_head(d).as_deref(), Some("origin/main"));
        std::fs::write(d.join("kept.txt"), "local\n").unwrap();
        git(d, &["commit", "-q", "-am", "local only"]);
        assert_eq!(upstream_holding_head(d), None, "not pushed yet");
    }

    #[test]
    fn gitignore_gets_anchored_lines_once() {
        let dir = repo();
        let d = dir.path();
        std::fs::write(d.join(".gitignore"), "*.log").unwrap();
        let added = add_to_gitignore(d, &["notes/todo.txt".into()], &[".claude".into()]).unwrap();
        assert_eq!(added, 2);
        let again = add_to_gitignore(d, &["notes/todo.txt".into()], &[]).unwrap();
        assert_eq!(again, 0);
        assert_eq!(
            std::fs::read_to_string(d.join(".gitignore")).unwrap(),
            "*.log\n/.claude/\n/notes/todo.txt\n"
        );
    }
}
