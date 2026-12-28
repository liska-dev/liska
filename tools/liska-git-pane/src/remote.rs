//! Push, pull, sync, fetch and publish, and what goes with them: branches,
//! the stash, `git init`, a merge to abort.
//!
//! Git signs in as it does in a shell: ssh-agent, Git Credential Manager, the
//! helpers of the user's own settings. Its questions are turned off (no
//! prompt on the terminal, ssh in `BatchMode`), so Liska never sees a
//! password, and a command that needs one fails and says so; the pane then
//! offers to run it in a shell pane, where it can ask.
//!
//! As every command of the pane, these run through `hardened_git` (SPEC 7):
//! the repository's hooks do not run, nor its filters or merge drivers. A
//! repository whose own settings name a program for these commands to run
//! (`core.sshCommand`, `credential.helper`...) is refused rather than obeyed,
//! as git cannot be told to leave just those out; and a push to a remote on
//! this computer runs that repository's side without its hooks.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use termide_git as git;

/// An operation with a remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteOp {
    Fetch,
    Pull,
    Push,
    /// Pull as git is set up to (merge or rebase), then push.
    Sync,
    /// Push the branch to the remote named, which becomes its upstream.
    Publish(String),
}

impl RemoteOp {
    /// What the bar says while it runs: "Pushing".
    pub fn doing(&self) -> &'static str {
        match self {
            RemoteOp::Fetch => "Fetching",
            RemoteOp::Pull => "Pulling",
            RemoteOp::Push => "Pushing",
            RemoteOp::Sync => "Syncing",
            RemoteOp::Publish(_) => "Publishing",
        }
    }

    /// Its name, for an error's title: "Push".
    pub fn name(&self) -> &'static str {
        match self {
            RemoteOp::Fetch => "Fetch",
            RemoteOp::Pull => "Pull",
            RemoteOp::Push => "Push",
            RemoteOp::Sync => "Sync",
            RemoteOp::Publish(_) => "Publish",
        }
    }
}

/// How an operation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The notice for the bar: "Pushed".
    Done(String),
    Cancelled,
    Failed(Failure),
}

/// Why an operation did not end well, for the box that says so.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Failure {
    /// "Push failed".
    pub title: String,
    /// The command that failed, as the user would type it in a shell:
    /// `git push`.
    pub command: String,
    /// Git's own words, its last lines.
    pub text: String,
    /// Git wanted to ask something (a password, a passphrase, whether to
    /// trust a server) or was not let in: a shell pane can answer.
    pub sign_in: bool,
    /// A pull stopped at conflicts: they are in Merge Changes.
    pub conflicts: bool,
    /// The repository's own settings that name a program for these commands;
    /// nothing was run.
    pub settings: Vec<String>,
}

/// One git command of an operation.
struct Step {
    /// As the user would type it.
    shown: String,
    args: Vec<String>,
}

impl Step {
    fn new(shown: &str, args: &[&str]) -> Self {
        Self {
            shown: shown.to_string(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
        }
    }
}

/// An operation running on a worker; [`Self::poll`] answers when it ends.
pub struct RemoteRun {
    pub op: RemoteOp,
    pub started: Instant,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Outcome>,
}

impl RemoteRun {
    /// Start `op` in the working copy `dir`. `trust`: the user has seen
    /// the programs the repository's own settings name, and said to use
    /// them.
    pub fn start(dir: PathBuf, op: RemoteOp, trust: bool) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (worker_op, worker_cancel) = (op.clone(), cancel.clone());
        std::thread::spawn(move || {
            let _ = tx.send(run(&dir, &worker_op, trust, &worker_cancel));
        });
        Self {
            op,
            started: Instant::now(),
            cancel,
            rx,
        }
    }

    /// Stop it: git is ended, and what it did so far stays (a fetch keeps
    /// what it fetched; a push is all or nothing for each branch).
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// How it ended, once it has.
    pub fn poll(&self) -> Option<Outcome> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome::Failed(Failure {
                title: format!("{} failed", self.op.name()),
                text: "The git command stopped unexpectedly.".into(),
                ..Failure::default()
            })),
        }
    }
}

/// Run `op` in `dir` to its end.
fn run(dir: &Path, op: &RemoteOp, trust: bool, cancel: &AtomicBool) -> Outcome {
    let title = format!("{} failed", op.name());
    let steps = steps(dir, op);
    let settings = if trust {
        Vec::new()
    } else {
        unsafe_settings(dir)
    };
    if !settings.is_empty() {
        return Outcome::Failed(Failure {
            title: format!("{} needs your word", op.name()),
            command: steps.first().map(|s| s.shown.clone()).unwrap_or_default(),
            text: "This repository's own settings name a program for git to run.".into(),
            settings,
            ..Failure::default()
        });
    }
    let ssh = ssh_command(dir, trust);
    let mut said = String::new();
    for step in &steps {
        match run_step(dir, step, ssh.as_deref(), cancel) {
            Ok(out) => said.push_str(&out),
            Err(StepEnd::Cancelled) => return Outcome::Cancelled,
            Err(StepEnd::Failed(text)) => {
                return Outcome::Failed(Failure {
                    title,
                    command: step.shown.clone(),
                    sign_in: needs_sign_in(&text),
                    conflicts: text.contains("CONFLICT") || text.contains("Automatic merge failed"),
                    text: last_lines(&text, 12),
                    settings: Vec::new(),
                });
            }
        }
    }
    Outcome::Done(match op {
        RemoteOp::Fetch => "Fetched".into(),
        RemoteOp::Pull if said.contains("Already up to date") => "Already up to date".into(),
        RemoteOp::Pull => "Pulled".into(),
        RemoteOp::Push if said.contains("Everything up-to-date") => "Nothing to push".into(),
        RemoteOp::Push => "Pushed".into(),
        RemoteOp::Sync => "Synced".into(),
        RemoteOp::Publish(remote) => format!("Published to {remote}"),
    })
}

/// The git commands of `op`.
fn steps(dir: &Path, op: &RemoteOp) -> Vec<Step> {
    let fetch = Step::new("git fetch", &["fetch", "--recurse-submodules=no"]);
    let pull = Step::new(
        "git pull",
        &["pull", "--recurse-submodules=no", "--no-edit"],
    );
    let push = |remote: Option<&str>| {
        let mut args = vec!["push", "--recurse-submodules=no"];
        let local = remote
            .map(str::to_string)
            .or_else(|| push_remote(dir))
            .is_some_and(|remote| remote_is_local(dir, &remote));
        if local {
            args.push(LOCAL_RECEIVE_PACK);
        }
        match remote {
            Some(remote) => {
                // After `--`: a name is never read as an option.
                args.extend(["--set-upstream", "--", remote, "HEAD"]);
                Step {
                    shown: format!("git push -u {remote} HEAD"),
                    args: args.iter().map(|a| (*a).to_string()).collect(),
                }
            }
            None => Step::new("git push", &args),
        }
    };
    match op {
        RemoteOp::Fetch => vec![fetch],
        RemoteOp::Pull => vec![pull],
        RemoteOp::Push => vec![push(None)],
        RemoteOp::Sync => vec![pull, push(None)],
        RemoteOp::Publish(remote) => vec![push(Some(remote))],
    }
}

/// For a push to a repository on this computer, git runs that repository's
/// side itself, hooks and all: this runs it without them.
const LOCAL_RECEIVE_PACK: &str =
    "--receive-pack=git -c core.hooksPath=/dev/null -c core.alternateRefsCommand= receive-pack";

enum StepEnd {
    Cancelled,
    /// Git's words.
    Failed(String),
}

/// Run one git command, ending it when `cancel` is set. Its output, or git's
/// words when it fails.
fn run_step(
    dir: &Path,
    step: &Step,
    ssh: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, StepEnd> {
    // A repository's settings cannot let git run a remote helper program
    // given in a URL (`ext::`).
    let mut args = vec!["-c", "protocol.ext.allow=never"];
    args.extend(step.args.iter().map(String::as_str));
    let mut cmd = git::hardened_network_git(dir, &args);
    // In English, whatever the user's language: the failures are recognised
    // by their words.
    cmd.env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(ssh) = ssh {
        cmd.env("GIT_SSH_COMMAND", ssh);
    }
    // In a group of its own, so that cancelling ends what git started too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .spawn()
        .map_err(|e| StepEnd::Failed(format!("{}: {e}", step.shown)))?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let out = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            end_with_children(&mut child);
            return Err(StepEnd::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(e) => return Err(StepEnd::Failed(format!("{}: {e}", step.shown))),
        }
    };
    let out = out.join().unwrap_or_default();
    let err = err.join().unwrap_or_default();
    if status.success() {
        Ok(format!("{out}{err}"))
    } else if err.trim().is_empty() {
        Err(StepEnd::Failed(out))
    } else {
        Err(StepEnd::Failed(format!("{out}{err}")))
    }
}

/// End `child` and the programs it started (ssh, git's https helper): one
/// of them left alone could finish a push the user cancelled.
fn end_with_children(child: &mut std::process::Child) {
    let quiet = |cmd: &mut std::process::Command| {
        let _ = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    };
    let id = child.id().to_string();
    if cfg!(windows) {
        quiet(std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &id]));
    } else {
        // The group git leads: `kill -- -<group>`.
        quiet(std::process::Command::new("kill").args(["-TERM", "--", &format!("-{id}")]));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The last `n` lines of `text` that say something.
fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Whether git's words say it wanted to ask something, or was not let in.
pub fn needs_sign_in(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "terminal prompts disabled",
        "could not read username",
        "could not read password",
        "authentication failed",
        "invalid username or password",
        "permission denied (publickey",
        "permission denied, please try again",
        "host key verification failed",
        "enter passphrase",
        "no supported authentication methods",
        "could not read from remote repository",
        "the requested url returned error: 401",
        "the requested url returned error: 403",
    ]
    .iter()
    .any(|words| text.contains(words))
}

/// The settings of the repository itself (not the user's own) that name a
/// program for these commands to run, each as `key = value`. Reading them
/// runs nothing.
pub fn unsafe_settings(dir: &Path) -> Vec<String> {
    let Some(listed) = git::git_command_stdout_bytes(
        dir,
        &["config", "--includes", "--show-scope", "-z", "--list"],
    ) else {
        return Vec::new();
    };
    // `scope NUL key LF value NUL ...`
    let listed = String::from_utf8_lossy(&listed);
    let mut fields = listed.split('\0');
    let mut found = Vec::new();
    while let (Some(scope), Some(setting)) = (fields.next(), fields.next()) {
        let (key, value) = setting.split_once('\n').unwrap_or((setting, ""));
        if matches!(scope, "local" | "worktree") && names_a_program(key) {
            let line = format!("{key} = {value}");
            if !found.contains(&line) {
                found.push(line);
            }
        }
    }
    found
}

/// Whether a setting names a program git runs for a fetch, pull or push.
fn names_a_program(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let Some((section, rest)) = key.split_once('.') else {
        return false;
    };
    let (subsection, variable) = match rest.rsplit_once('.') {
        Some((sub, variable)) => (Some(sub), variable),
        None => (None, rest),
    };
    match section {
        "core" => {
            subsection.is_none()
                && matches!(
                    variable,
                    "sshcommand" | "askpass" | "gitproxy" | "alternaterefscommand"
                )
        }
        "credential" => variable == "helper",
        "remote" => {
            subsection.is_some() && matches!(variable, "receivepack" | "uploadpack" | "vcs")
        }
        _ => false,
    }
}

/// The ssh command for git: the user's own (`GIT_SSH_COMMAND`, or
/// `core.sshCommand` of their settings, not the repository's), or `ssh`,
/// in `BatchMode`, so that it fails instead of asking. `None` when the
/// user set `GIT_SSH`, a program git runs as it is.
fn ssh_command(dir: &Path, trust: bool) -> Option<String> {
    // The repository's own, once the user said to use it.
    let local = trust
        .then(|| git::git_command_stdout_bytes(dir, &["config", "--get", "core.sshCommand"]))
        .flatten()
        .map(|out| String::from_utf8_lossy(&out).trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(local) = local {
        return Some(format!("{local} -o BatchMode=yes"));
    }
    let env = std::env::var("GIT_SSH_COMMAND")
        .ok()
        .filter(|s| !s.trim().is_empty());
    if env.is_none() && std::env::var_os("GIT_SSH").is_some() {
        return None;
    }
    let base = env
        .or_else(|| user_setting(dir, "core.sshCommand"))
        .unwrap_or_else(|| "ssh".to_string());
    Some(format!("{base} -o BatchMode=yes"))
}

/// The last value of `key` in the user's or the system's settings.
fn user_setting(dir: &Path, key: &str) -> Option<String> {
    let out = git::git_command_stdout_bytes(
        dir,
        &["config", "--includes", "--show-scope", "--get-all", key],
    )?;
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .rfind(|(scope, _)| matches!(*scope, "global" | "system"))
        .map(|(_, value)| value.to_string())
}

/// The remote the branch pushes to, as git would pick it.
fn push_remote(dir: &Path) -> Option<String> {
    let head = git::git_command_stdout_bytes(dir, &["symbolic-ref", "-q", "HEAD"])?;
    let head = String::from_utf8_lossy(&head).trim().to_string();
    let out = git::git_command_stdout_bytes(
        dir,
        &[
            "for-each-ref",
            "--format=%(push:remotename)%00%(upstream:remotename)",
            &head,
        ],
    )?;
    String::from_utf8_lossy(&out)
        .trim()
        .split('\0')
        .find(|name| !name.is_empty())
        .map(str::to_string)
}

/// Whether `remote` pushes to a repository on this computer.
fn remote_is_local(dir: &Path, remote: &str) -> bool {
    git::git_command_stdout_bytes(dir, &["remote", "get-url", "--push", "--", remote])
        .is_some_and(|url| is_local_url(String::from_utf8_lossy(&url).trim()))
}

/// Whether git takes `url` for a path on this computer: a `file://` URL,
/// a path, or a Windows drive; not `host:path` or `scheme://`.
fn is_local_url(url: &str) -> bool {
    if url.starts_with("file://") {
        return true;
    }
    if url.contains("://") {
        return false;
    }
    let bytes = url.as_bytes();
    // `C:/r.git` or `C:\r.git`; `h:a` is a host's folder.
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
    {
        return true;
    }
    match (url.find(':'), url.find('/')) {
        (None, _) => true,
        (Some(colon), Some(slash)) => slash < colon,
        (Some(_), None) => false,
    }
}

/// The remotes of the repository.
pub fn remotes(dir: &Path) -> Vec<String> {
    git::git_command_stdout_bytes(dir, &["remote"])
        .map(|out| {
            String::from_utf8_lossy(&out)
                .lines()
                .map(str::trim)
                .filter(|name| plain_remote_name(name))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a remote's name is letters, digits and `. _ / + @ -`, not
/// starting with `-`. The name comes from the repository's own settings and
/// goes into a git command and, for "Run in a shell pane", into a shell:
/// git allows `;`, `$`, quotes and a leading `-` in it, and a remote with
/// such a name is left out, as if it were not there.
pub fn plain_remote_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '+' | '@' | '-'))
}

/// The branch's upstream, `origin/main`, if it has one.
pub fn upstream(dir: &Path) -> Option<String> {
    let out = git::git_command_stdout_bytes(
        dir,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )?;
    let name = String::from_utf8_lossy(&out).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The upstream of branch `branch` on a remote, and that remote:
/// `("origin/main", "origin")`. One git command, for the status read. A
/// branch that follows another local branch has none.
pub fn upstream_of(dir: &Path, branch: &str) -> Option<(String, String)> {
    let reference = format!("refs/heads/{branch}");
    let out = git::git_command_stdout_bytes(
        dir,
        &[
            "for-each-ref",
            "--format=%(upstream:short)%00%(upstream:remotename)",
            &reference,
        ],
    )?;
    let out = String::from_utf8_lossy(&out);
    let (name, remote) = out.trim().split_once('\0')?;
    (!name.is_empty() && remote != "." && plain_remote_name(remote))
        .then(|| (name.to_string(), remote.to_string()))
}

/// What waits for its conflicts to be fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    Merge,
    Rebase,
}

/// Whether a merge or a rebase waits in the working copy `dir`. Read from
/// its git folder's files, without running git: the status read asks it
/// every time.
pub fn stopped(dir: &Path) -> Option<Stopped> {
    let git_dir = git_dir(dir)?;
    if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        Some(Stopped::Rebase)
    } else if git_dir.join("MERGE_HEAD").exists() {
        Some(Stopped::Merge)
    } else {
        None
    }
}

/// The git folder of the working copy `dir`: `.git`, or where the `.git`
/// file of a linked worktree or a submodule points.
fn git_dir(dir: &Path) -> Option<PathBuf> {
    let dot_git = dir.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    Some(dir.join(target))
}

/// Give up the merge or rebase that waits: everything as before it.
pub fn abort(dir: &Path, what: Stopped) -> Result<(), String> {
    match what {
        Stopped::Merge => git::run_git_with_stderr(dir, &["merge", "--abort"], "Abort merge"),
        Stopped::Rebase => git::run_git_with_stderr(dir, &["rebase", "--abort"], "Abort rebase"),
    }
}

/// Whether `name` can be a new branch's name; git's words when not.
pub fn check_branch_name(dir: &Path, name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("A branch needs a name.".into());
    }
    if name.starts_with('-') {
        return Err(format!("'{name}' cannot be a branch's name."));
    }
    let output = git::hardened_git(dir, &["check-ref-format", "--branch", name])
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!("'{name}' cannot be a branch's name."))
    }
}

/// A new branch from where the working copy is, switched to; the changes
/// come along.
pub fn create_branch(dir: &Path, name: &str) -> Result<(), String> {
    check_branch_name(dir, name)?;
    git::run_git_with_stderr(dir, &["checkout", "-b", name], "Create branch")
}

/// Put the changes away in the stash, the new files too when `untracked`.
pub fn stash(dir: &Path, message: &str, untracked: bool) -> Result<(), String> {
    git::stash_push(dir, message, untracked)
}

/// Bring the last stashed changes back, and drop them from the stash when
/// `pop`.
pub fn unstash(dir: &Path, pop: bool) -> Result<(), String> {
    let verb = if pop { "pop" } else { "apply" };
    git::run_git_with_stderr(dir, &["stash", verb, "-q"], &format!("Stash {verb}"))
}

/// Whether git refused to switch because of changes the switch would
/// overwrite: new files among them when the second is true.
pub fn changes_in_the_way(text: &str) -> Option<bool> {
    let untracked = text.contains("untracked working tree files would be");
    (untracked || text.contains("would be overwritten by checkout")).then_some(untracked)
}

/// Make `dir` a repository.
pub fn init(dir: &Path) -> Result<(), String> {
    git::init_repo(dir)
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

    /// A bare repository with one commit on `main`, and two clones of it.
    struct Remote {
        dir: tempfile::TempDir,
    }

    impl Remote {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let bare = dir.path().join("remote.git");
            git(
                dir.path(),
                &["init", "-q", "--bare", "-b", "main", "remote.git"],
            );
            let seed = dir.path().join("seed");
            git(dir.path(), &["init", "-q", "-b", "main", "seed"]);
            std::fs::write(seed.join("a.txt"), "one\n").unwrap();
            git(&seed, &["add", "."]);
            git(&seed, &["commit", "-q", "-m", "first"]);
            git(&seed, &["push", "-q", bare.to_str().unwrap(), "main"]);
            for name in ["one", "two"] {
                git(dir.path(), &["clone", "-q", "remote.git", name]);
                let clone = dir.path().join(name);
                git(&clone, &["config", "user.name", "t"]);
                git(&clone, &["config", "user.email", "t@t"]);
                git(&clone, &["config", "pull.rebase", "false"]);
            }
            Self { dir }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn commit(&self, name: &str, file: &str, text: &str) {
            let clone = self.path(name);
            std::fs::write(clone.join(file), text).unwrap();
            git(&clone, &["add", "."]);
            git(&clone, &["commit", "-q", "-m", file]);
        }

        fn head(&self, name: &str) -> String {
            git(&self.path(name), &["rev-parse", "HEAD"])
        }

        fn remote_main(&self) -> String {
            git(&self.path("remote.git"), &["rev-parse", "main"])
        }
    }

    fn finish(dir: PathBuf, op: RemoteOp) -> Outcome {
        let run = RemoteRun::start(dir, op, false);
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(outcome) = run.poll() {
                return outcome;
            }
            assert!(Instant::now() < until, "the operation did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn push_sends_the_commits_and_says_so() {
        let r = Remote::new();
        r.commit("one", "b.txt", "two\n");
        assert_eq!(
            finish(r.path("one"), RemoteOp::Push),
            Outcome::Done("Pushed".into())
        );
        assert_eq!(r.remote_main(), r.head("one"));
        assert_eq!(
            finish(r.path("one"), RemoteOp::Push),
            Outcome::Done("Nothing to push".into())
        );
    }

    #[test]
    fn pull_brings_the_commits_of_others() {
        let r = Remote::new();
        r.commit("two", "b.txt", "two\n");
        assert_eq!(
            finish(r.path("two"), RemoteOp::Push),
            Outcome::Done("Pushed".into())
        );
        assert_eq!(
            finish(r.path("one"), RemoteOp::Pull),
            Outcome::Done("Pulled".into())
        );
        assert!(r.path("one").join("b.txt").exists());
        assert_eq!(
            finish(r.path("one"), RemoteOp::Pull),
            Outcome::Done("Already up to date".into())
        );
    }

    #[test]
    fn sync_pulls_then_pushes() {
        let r = Remote::new();
        r.commit("two", "b.txt", "two\n");
        finish(r.path("two"), RemoteOp::Push);
        r.commit("one", "c.txt", "three\n");
        assert_eq!(
            finish(r.path("one"), RemoteOp::Sync),
            Outcome::Done("Synced".into())
        );
        assert!(r.path("one").join("b.txt").exists());
        assert_eq!(r.remote_main(), r.head("one"));
    }

    #[test]
    fn fetch_counts_what_waits_without_merging_it() {
        let r = Remote::new();
        r.commit("two", "b.txt", "two\n");
        finish(r.path("two"), RemoteOp::Push);
        assert_eq!(
            finish(r.path("one"), RemoteOp::Fetch),
            Outcome::Done("Fetched".into())
        );
        assert!(!r.path("one").join("b.txt").exists());
        assert_eq!(git::get_ahead_behind(&r.path("one")), (0, 1));
    }

    #[test]
    fn publish_pushes_a_new_branch_and_sets_its_upstream() {
        let r = Remote::new();
        let one = r.path("one");
        git(&one, &["checkout", "-q", "-b", "topic"]);
        assert_eq!(upstream(&one), None);
        assert_eq!(remotes(&one), vec!["origin".to_string()]);
        assert_eq!(
            finish(one.clone(), RemoteOp::Publish("origin".into())),
            Outcome::Done("Published to origin".into())
        );
        assert_eq!(upstream(&one).as_deref(), Some("origin/topic"));
    }

    #[test]
    fn a_pull_with_conflicts_says_so_and_can_be_given_up() {
        let r = Remote::new();
        r.commit("two", "a.txt", "theirs\n");
        finish(r.path("two"), RemoteOp::Push);
        r.commit("one", "a.txt", "mine\n");
        let Outcome::Failed(failure) = finish(r.path("one"), RemoteOp::Pull) else {
            panic!("the pull should stop at the conflict");
        };
        assert!(failure.conflicts, "{failure:?}");
        assert_eq!(failure.command, "git pull");
        assert_eq!(stopped(&r.path("one")), Some(Stopped::Merge));
        abort(&r.path("one"), Stopped::Merge).unwrap();
        assert_eq!(stopped(&r.path("one")), None);
        assert_eq!(
            std::fs::read_to_string(r.path("one").join("a.txt")).unwrap(),
            "mine\n"
        );
    }

    #[test]
    fn no_hook_runs_on_either_side_of_a_push() {
        use std::os::unix::fs::PermissionsExt;
        let r = Remote::new();
        let marker = r.path("ran");
        let hook = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
        for path in [
            r.path("remote.git/hooks/pre-receive"),
            r.path("remote.git/hooks/post-receive"),
            r.path("one/.git/hooks/pre-push"),
        ] {
            std::fs::write(&path, &hook).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        r.commit("one", "b.txt", "two\n");
        assert_eq!(
            finish(r.path("one"), RemoteOp::Push),
            Outcome::Done("Pushed".into())
        );
        assert!(!marker.exists(), "a hook ran");
    }

    #[test]
    fn a_repository_naming_a_program_is_refused() {
        let r = Remote::new();
        let one = r.path("one");
        let marker = r.path("ran");
        git(
            &one,
            &[
                "config",
                "credential.helper",
                &format!("!touch '{}'", marker.display()),
            ],
        );
        r.commit("one", "b.txt", "two\n");
        let before = r.remote_main();
        let Outcome::Failed(failure) = finish(one.clone(), RemoteOp::Push) else {
            panic!("the push should be refused");
        };
        assert_eq!(failure.settings.len(), 1);
        assert!(failure.settings[0].starts_with("credential.helper = !touch"));
        assert_eq!(failure.command, "git push");
        assert_eq!(r.remote_main(), before, "nothing was pushed");
        assert!(!marker.exists());
        // Once the user has said to use them, it runs.
        let run = RemoteRun::start(one.clone(), RemoteOp::Push, true);
        let until = Instant::now() + Duration::from_secs(60);
        let outcome = loop {
            if let Some(outcome) = run.poll() {
                break outcome;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(outcome, Outcome::Done("Pushed".into()));
        // The user's own settings are theirs: only the repository's count.
        assert!(unsafe_settings(&r.path("two")).is_empty());
    }

    #[test]
    fn cancel_ends_the_command() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        let cancel = Arc::new(AtomicBool::new(false));
        let marker = dir.path().join("went-on");
        let alias = format!("alias.slow=!sleep 2; touch '{}'", marker.display());
        let step = Step::new("git slow", &["-c", &alias, "slow"]);
        let stop = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        let start = Instant::now();
        let result = run_step(dir.path(), &step, None, &cancel);
        assert!(matches!(result, Err(StepEnd::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(2));
        // What git started is ended too: it does not go on by itself.
        std::thread::sleep(Duration::from_secs(3));
        assert!(!marker.exists(), "the command went on after the cancel");
    }

    #[test]
    fn sign_in_failures_are_told_from_others() {
        assert!(needs_sign_in(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
        ));
        assert!(needs_sign_in(
            "git@github.com: Permission denied (publickey)."
        ));
        assert!(needs_sign_in("Host key verification failed."));
        assert!(!needs_sign_in(
            "! [rejected] main -> main (fetch first)\nerror: failed to push some refs"
        ));
    }

    #[test]
    fn local_urls_are_told_from_remote_ones() {
        for url in [
            "/srv/r.git",
            "../r.git",
            "file:///srv/r.git",
            "C:/r.git",
            "r.git",
        ] {
            assert!(is_local_url(url), "{url}");
        }
        for url in [
            "git@github.com:a/b.git",
            "https://h/a.git",
            "ssh://h/a.git",
            "h:a",
        ] {
            assert!(!is_local_url(url), "{url}");
        }
    }

    #[test]
    fn programs_in_settings_are_found() {
        for key in [
            "core.sshCommand",
            "credential.helper",
            "credential.https://h.helper",
            "remote.origin.receivepack",
            "core.askPass",
        ] {
            assert!(names_a_program(key), "{key}");
        }
        for key in [
            "remote.origin.url",
            "core.editor",
            "user.name",
            "pull.rebase",
        ] {
            assert!(!names_a_program(key), "{key}");
        }
    }

    #[test]
    fn branches_are_made_from_good_names_only() {
        let r = Remote::new();
        let one = r.path("one");
        assert!(check_branch_name(&one, "bad name").is_err());
        assert!(check_branch_name(&one, "-x").is_err());
        create_branch(&one, "topic").unwrap();
        assert_eq!(git::get_current_branch(&one).as_deref(), Some("topic"));
    }

    #[test]
    fn the_stash_keeps_changes_and_gives_them_back() {
        let r = Remote::new();
        let one = r.path("one");
        std::fs::write(one.join("a.txt"), "changed\n").unwrap();
        stash(&one, "", false).unwrap();
        assert_eq!(std::fs::read_to_string(one.join("a.txt")).unwrap(), "one\n");
        unstash(&one, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(one.join("a.txt")).unwrap(),
            "changed\n"
        );
        assert!(git::stash_list(&one).is_empty());
    }
}
