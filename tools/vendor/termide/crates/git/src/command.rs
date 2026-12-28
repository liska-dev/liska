//! Git command execution utilities.
//!
//! Internal helpers for executing git commands with proper error handling.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::wsl::WslDir;

/// Build a `git` command hardened so it can never block on or corrupt the
/// controlling terminal: git's interactive credential prompt is disabled and
/// stdin is detached. Used for local, non-network git invocations (status, log,
/// diff, blame, …).
///
/// Liska: it is also hardened against the repository's own configuration,
/// so that looking at a folder never runs a program the folder names (see
/// [`untrusted_repo_args`]).
pub fn hardened_git(dir: &Path, args: &[&str]) -> Command {
    let mut args = untrusted_repo_args(dir, args);
    let mut cmd = git_in(dir);
    if let Some(wsl) = WslDir::of(dir) {
        let given: Vec<&str> = args.iter().map(String::as_str).collect();
        let subcommand = given
            .get(subcommand_index(&given))
            .map(|s| (*s).to_string());
        args = wsl.args(args, subcommand.as_deref());
    }
    cmd.args(args)
        .env("PATH", termide_fsutil::absolute_path_var())
        .env("GIT_TERMINAL_PROMPT", "0")
        // No editor is ever wanted: stdin is detached. Set here, the
        // repository's `core.editor` and `sequence.editor` are not used.
        .env("GIT_EDITOR", "true")
        .env("GIT_SEQUENCE_EDITOR", "true")
        .stdin(Stdio::null());
    override_values(&mut cmd);
    cmd
}

/// Liska: [`hardened_git`] for a fetch, pull or push, which needs a
/// transport: everything of it but the two settings that forbid one. The
/// caller answers for what the repository's settings name for the transport.
pub fn hardened_network_git(dir: &Path, args: &[&str]) -> Command {
    let mut args = repo_args(dir, args, true);
    let mut cmd = git_in(dir);
    if let Some(wsl) = WslDir::of(dir) {
        let given: Vec<&str> = args.iter().map(String::as_str).collect();
        let subcommand = given
            .get(subcommand_index(&given))
            .map(|s| (*s).to_string());
        args = wsl.args(args, subcommand.as_deref());
    }
    cmd.args(args)
        .env("PATH", termide_fsutil::absolute_path_var())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_SEQUENCE_EDITOR", "true")
        .stdin(Stdio::null());
    override_values(&mut cmd);
    cmd.env_remove("GIT_NO_LAZY_FETCH");
    cmd
}

/// The values `--config-env` overrides take, see [`Override::push_to`].
pub(crate) const OVERRIDE_VALUES: [(&str, &str); 3] = [
    ("LISKA_GIT_EMPTY", ""),
    ("LISKA_GIT_FALSE", "false"),
    ("LISKA_GIT_DIRTY", "dirty"),
];

fn override_values(cmd: &mut Command) {
    for (name, value) in OVERRIDE_VALUES {
        cmd.env(name, value);
    }
    // A local command never fetches what a partial clone lacks (git 2.45+;
    // older ones are held by `protocol.allow=never`).
    cmd.env("GIT_NO_LAZY_FETCH", "1");
}

/// `git` set to run in `dir`: inside the distribution when `dir` is a folder
/// of a WSL one (see [`crate::wsl`]).
fn git_in(dir: &Path) -> Command {
    if let Some(wsl) = WslDir::of(dir) {
        return wsl.git();
    }
    let mut cmd = Command::new("git");
    cmd.current_dir(dir);
    cmd
}

/// An absolute path a git command run in `dir` printed, such as the answer to
/// `rev-parse --show-toplevel`.
pub(crate) fn path_from_git(dir: &Path, printed: &str) -> PathBuf {
    let printed = printed.trim();
    WslDir::of(dir).map_or_else(|| PathBuf::from(printed), |wsl| wsl.windows_path(printed))
}

/// Settings given to every local git command so that the repository's
/// configuration cannot make git start a program:
/// - `core.fsmonitor` names a program run by `status`, `diff`, `add`...;
/// - `core.hooksPath` (and `.git/hooks`) holds programs run on index
///   writes, commits and checkouts;
/// - `core.pager` is a program (output is captured, so none is wanted);
/// - `log.showSignature` runs `gpg.program` from `log` and `show`;
/// - a dirty submodule is found by running `git status` inside it, under
///   that submodule's own configuration. With `dirty`, a submodule is
///   compared by its commit only.
///
/// `--no-optional-locks` keeps looking from writing: without it `status` and
/// `diff` refresh `.git/index`, and a panel that watches the repository would
/// see its own change and read again, for ever. Given as an argument, not as
/// `GIT_OPTIONAL_LOCKS`, so that it also reaches git inside a WSL distribution.
const UNTRUSTED_REPO_GLOBALS: &[&str] = &[
    "--no-pager",
    "--no-optional-locks",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.pager=cat",
    "-c",
    "log.showSignature=false",
    "-c",
    "diff.ignoreSubmodules=dirty",
    // Liska: `commit` and others tidy up now and then, and a tidy-up runs
    // `gc.recentObjectsHook` and the like.
    "-c",
    "gc.auto=0",
    // Liska: no local command reaches a remote. A repository marked as a
    // partial clone makes `rev-list`, `diff` or `checkout` fetch an object it
    // lacks, through whatever its settings name: `core.sshCommand`, a
    // credential helper, `remote.<name>.uploadpack`. These two must stay
    // last: [`repo_args`] leaves them out for a fetch, pull or push.
    "-c",
    "protocol.allow=never",
    "-c",
    "core.sshCommand=false",
];

/// How many of [`UNTRUSTED_REPO_GLOBALS`], from its end, forbid a transport.
const NO_TRANSPORT_GLOBALS: usize = 4;

/// One setting forced over the repository's own.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Override {
    key: String,
    value: &'static str,
}

impl Override {
    fn new(key: impl Into<String>, value: &'static str) -> Self {
        Self {
            key: key.into(),
            value,
        }
    }

    /// As `-c key=value`; or, for a key with `=` in it (a filter named
    /// `x=y`), as `--config-env=key=VARIABLE`: git cuts a `-c` at the first
    /// `=`, which would set another key and leave the program in force, and
    /// cuts `--config-env` at the last.
    fn push_to(&self, out: &mut Vec<String>) {
        if self.key.contains('=') {
            let variable = OVERRIDE_VALUES
                .iter()
                .find(|(_, value)| *value == self.value)
                .map_or("LISKA_GIT_EMPTY", |(name, _)| name);
            out.push(format!("--config-env={}={variable}", self.key));
        } else {
            out.push("-c".to_string());
            out.push(format!("{}={}", self.key, self.value));
        }
    }
}

/// The folder whose `.git` the commands run in `dir` use: the working copy
/// git must act in, whatever the repository's `core.worktree` says.
fn work_tree_root(dir: &Path) -> Option<&Path> {
    if !dir.is_absolute() {
        return None;
    }
    dir.ancestors()
        .find(|folder| folder.join(".git").symlink_metadata().is_ok())
}

/// `args` for a git command run in a directory that is not trusted, with
/// what keeps the repository's configuration from starting a program:
///
/// 1. [`UNTRUSTED_REPO_GLOBALS`] in front;
/// 2. an empty override for each program the repository's own configuration
///    names for a filter, a merge driver or signing ([`repo_program_keys`]);
/// 3. `--no-ext-diff` and `--no-textconv` on the commands that make diffs:
///    `diff.external`, and the `command` and `textconv` of a diff driver
///    picked through `.gitattributes`, cannot be switched off by an override
///    without breaking the diff.
///
/// The user's own global and system configuration is trusted and left alone,
/// except that external diff and textconv programs are not used either.
pub(crate) fn untrusted_repo_args(dir: &Path, args: &[&str]) -> Vec<String> {
    repo_args(dir, args, false)
}

/// [`untrusted_repo_args`]; with `network`, without what forbids a transport.
///
/// Liska adds, after the globals:
/// 4. `--work-tree=<the folder holding .git>`: a repository's own
///    `core.worktree` would otherwise point every command, discarding and
///    switching branches among them, at any folder it likes;
/// 5. `submodule.<name>.ignore=dirty` for each submodule `.gitmodules`
///    names: its `ignore = none` there beats `diff.ignoreSubmodules`, and git
///    then runs `status` inside the submodule under the submodule's own
///    configuration, filters included.
fn repo_args(dir: &Path, args: &[&str], network: bool) -> Vec<String> {
    let globals = if network {
        &UNTRUSTED_REPO_GLOBALS[..UNTRUSTED_REPO_GLOBALS.len() - NO_TRANSPORT_GLOBALS]
    } else {
        UNTRUSTED_REPO_GLOBALS
    };
    let mut out: Vec<String> = globals.iter().map(|s| (*s).to_string()).collect();
    let at = subcommand_index(args);
    let root = work_tree_root(dir);
    // `init` and `clone` make a repository: there is none to pin yet.
    if let Some(root) = root.filter(|_| !matches!(args.get(at), Some(&("init" | "clone")))) {
        let shown = match WslDir::of(root) {
            Some(wsl) => wsl.linux_path().to_string(),
            None => root.to_string_lossy().into_owned(),
        };
        out.push(format!("--work-tree={shown}"));
    }
    for forced in repo_overrides(dir, root) {
        forced.push_to(&mut out);
    }
    out.extend(args.iter().take(at + 1).map(|s| (*s).to_string()));
    let rest = args.get(at + 1..).unwrap_or_default();
    let (flags, skip): (&[&str], usize) = match args.get(at).copied() {
        Some("diff" | "diff-index" | "diff-files") => (
            &["--no-ext-diff", "--no-textconv", "--ignore-submodules=dirty"],
            0,
        ),
        Some("show" | "log" | "diff-tree") => (&["--no-ext-diff", "--no-textconv"], 0),
        Some("status") => (&["--ignore-submodules=dirty"], 0),
        Some("blame") => (&["--no-textconv"], 0),
        // The options of `stash show` are diff options, after `show`.
        Some("stash") if rest.first() == Some(&"show") => {
            out.push("show".to_string());
            (&["--no-ext-diff", "--no-textconv"], 1)
        }
        _ => (&[], 0),
    };
    out.extend(flags.iter().map(|s| (*s).to_string()));
    out.extend(rest.iter().skip(skip).map(|s| (*s).to_string()));
    out
}

/// Where the subcommand is in `args`: after git's own options, of which
/// `-c` and `-C` take a value.
fn subcommand_index(args: &[&str]) -> usize {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match *arg {
            "-c" | "-C" => i += 2,
            option if option.starts_with('-') => i += 1,
            _ => break,
        }
    }
    i
}

/// Whether a configuration key (lower case, as git lists them) names a
/// program git runs for a path or an object without being asked to by name:
/// a filter (`status`, `diff`, `add`, `checkout` run it), a merge driver
/// (`stash pop`, `checkout -m`), the signing program (`commit`), the
/// program that names the ssh signing key (`commit` with `gpg.format=ssh`
/// and no `user.signingKey`), or a hook defined in the configuration
/// (`hook.<name>.command`, in git versions that have them: these run
/// whatever `core.hooksPath` says).
fn is_program_key(key: &str) -> bool {
    let Some((section, name)) = key.split_once('.') else {
        return false;
    };
    let variable = name.rsplit_once('.').map_or(name, |(_, variable)| variable);
    match section {
        "filter" => matches!(variable, "clean" | "smudge" | "process"),
        "merge" => variable == "driver",
        "gpg" => matches!(variable, "program" | "defaultkeycommand"),
        // Liska: git-lfs, where the user has it installed, runs the transfer
        // program a repository names.
        "lfs" => matches!(variable, "path" | "standalonetransferagent"),
        "hook" => variable == "command" && name.contains('.'),
        _ => false,
    }
}

/// The keys of [`is_program_key`] set by the repository `dir` is in: in its
/// own configuration file, or one for a work tree. Empty outside a
/// repository. Reading the configuration runs nothing.
///
/// Asked of git once per directory every [`PROGRAM_KEYS_TTL`]: a status
/// refresh runs a handful of commands in a row.
/// Every setting forced over those of the repository `dir` is in, whose
/// working copy is `root`.
fn repo_overrides(dir: &Path, root: Option<&Path>) -> Vec<Override> {
    let mut out = Vec::new();
    for key in repo_program_keys(dir) {
        // A hook defined in the configuration is also switched off by name.
        let hook = key
            .strip_prefix("hook.")
            .and_then(|rest| rest.strip_suffix(".command"))
            .map(|name| Override::new(format!("hook.{name}.enabled"), "false"));
        out.push(Override::new(key, ""));
        out.extend(hook);
    }
    if let Some(root) = root {
        for name in submodule_names(root) {
            out.push(Override::new(format!("submodule.{name}.ignore"), "dirty"));
        }
    }
    out
}

/// The submodules `.gitmodules` of the working copy `root` names. Read as
/// text: the file is the folder's own, and asking git to parse it for every
/// command would cost a process each time.
fn submodule_names(root: &Path) -> Vec<String> {
    let file = root.join(".gitmodules");
    // A link or anything but a small regular file is not read.
    let small = file
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() <= 1 << 20);
    if !small {
        return Vec::new();
    }
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Vec::new();
    };
    let mut names: Vec<String> = text.lines().filter_map(submodule_section).collect();
    names.sort();
    names.dedup();
    names
}

/// The name in a `[submodule "name"]` line, with git's escapes undone.
fn submodule_section(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix('[')?.trim_start();
    let rest = rest.strip_prefix("submodule")?.trim_start();
    let quoted = rest.strip_prefix('"')?;
    let mut name = String::new();
    let mut chars = quoted.chars();
    loop {
        match chars.next()? {
            '"' => break,
            '\\' => name.push(chars.next()?),
            c => name.push(c),
        }
    }
    (!name.is_empty() && !name.contains(['\n', '\0'])).then_some(name)
}

fn repo_program_keys(dir: &Path) -> Vec<String> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    const PROGRAM_KEYS_TTL: Duration = Duration::from_secs(2);
    /// Per directory: when its keys were read, and the keys.
    type Seen = HashMap<PathBuf, (Instant, Vec<String>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

    {
        let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let seen = seen.get_or_insert_with(HashMap::new);
        seen.retain(|_, (at, _)| at.elapsed() < PROGRAM_KEYS_TTL);
        if let Some((_, keys)) = seen.get(dir) {
            return keys.clone();
        }
    }
    // Not under the lock: git commands for other directories, on other
    // threads, do not wait for this one's configuration to be read. Two
    // threads may read the same directory at once; both get the same answer.
    let keys = read_repo_program_keys(dir);
    SEEN.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(dir.to_path_buf(), (Instant::now(), keys.clone()));
    keys
}

fn read_repo_program_keys(dir: &Path) -> Vec<String> {
    let list = |scope: &[&str]| {
        git_in(dir)
            .args(["--no-pager", "config", "--includes", "--name-only", "-z"])
            .args(scope)
            .arg("--list")
            .env("PATH", termide_fsutil::absolute_path_var())
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let mut keys = Vec::new();
    // Every scope with its name, so that the repository's and a work tree's
    // settings are told from the user's: `scope NUL key NUL ...`.
    if let Some(listed) = list(&["--show-scope"]) {
        let mut fields = listed.split('\0');
        while let (Some(scope), Some(key)) = (fields.next(), fields.next()) {
            if matches!(scope, "local" | "worktree") && is_program_key(key) {
                keys.push(key.to_string());
            }
        }
    } else if let Some(listed) = list(&["--local"]) {
        // A git too old for `--show-scope`, or not a repository (and then
        // this fails as well: nothing to override).
        keys.extend(
            listed
                .split('\0')
                .filter(|key| is_program_key(key))
                .map(str::to_string),
        );
    }
    keys.sort();
    keys.dedup();
    keys
}

/// Authentication mode for a network git command.
pub enum SshAuth<'a> {
    /// Non-interactive: agent only, ssh runs in `BatchMode`. A missing
    /// passphrase fails cleanly instead of prompting on the terminal.
    Batch,
    /// Supply a known secret via an askpass helper: the SSH key passphrase
    /// (`SSH_ASKPASS`) or an HTTPS password (`GIT_ASKPASS`). `helper` is the
    /// askpass program (the termide binary in askpass mode); it reads the
    /// secret from `secret_file` and answers git's "Username for" prompt with
    /// `username`. Used to retry after termide collected the credentials.
    Askpass {
        helper: &'a Path,
        secret_file: &'a Path,
        username: Option<&'a str>,
    },
}

/// Build a hardened `git` command for a NETWORK operation (fetch/pull/push).
///
/// Network operations can trigger ssh / credential prompts. Without hardening,
/// ssh opens `/dev/tty` directly to ask for a key passphrase and writes the
/// prompt straight over the TUI. Here stdin is detached and git's own prompt is
/// disabled. With [`SshAuth::Batch`] ssh runs in `BatchMode` (no prompts; keys
/// in ssh-agent still work); with [`SshAuth::Askpass`] ssh is pointed at a
/// non-interactive askpass helper that supplies a passphrase termide already
/// holds. `stdout`/`stderr` are piped for the caller to capture; the command is
/// returned ready to `.spawn()`.
///
/// The messages are kept in English (`LC_ALL=C`): the credential failures
/// are recognised by their wording, which a translated git would change.
pub fn network_command(repo: &Path, args: &[&str], auth: SshAuth) -> Command {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(repo)
        // git and what it starts (ssh, the hooks' programs) are looked for
        // outside the repository only.
        .env("PATH", termide_fsutil::absolute_path_var())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match auth {
        SshAuth::Batch => {
            cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        SshAuth::Askpass {
            helper,
            secret_file,
            username,
        } => {
            // Force ssh to use our askpass helper instead of /dev/tty, and feed
            // it the passphrase via the secret file. DISPLAY is a fallback for
            // ssh older than the SSH_ASKPASS_REQUIRE support (8.4).
            cmd.env("SSH_ASKPASS", helper)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("GIT_ASKPASS", helper)
                .env("TERMIDE_ASKPASS_FILE", secret_file)
                .env("DISPLAY", ":0");
            if let Some(user) = username {
                cmd.env("TERMIDE_ASKPASS_USER", user);
            }
        }
    }
    cmd
}

/// Execute a git command in the specified directory.
/// Returns None if the command fails or git is not available.
pub(crate) fn git_command(dir: &Path, args: &[&str]) -> Option<Output> {
    hardened_git(dir, args)
        .output()
        .ok()
        .filter(|output| output.status.success())
}

/// Execute a git command and return stdout as String.
pub(crate) fn git_command_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    git_command(dir, args).and_then(|output| String::from_utf8(output.stdout).ok())
}

/// Execute a git command and return raw stdout. For output that carries
/// file names: one name that is not UTF-8 must not discard the rest.
pub fn git_command_stdout_bytes(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    git_command(dir, args).map(|output| output.stdout)
}

/// A path as git printed it with `-z`: raw bytes, unquoted. Lossless on
/// Unix; elsewhere git writes UTF-8 and anything else is replaced.
pub fn path_from_git_bytes(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Split `-z` output into its NUL-terminated fields.
pub fn nul_fields(stdout: &[u8]) -> impl Iterator<Item = &[u8]> {
    stdout
        .strip_suffix(b"\0")
        .unwrap_or(stdout)
        .split(|&b| b == 0)
        .filter(|field| !field.is_empty())
}

/// Read a file's content as of `HEAD`, using hardened git so a credential or
/// ssh prompt can never reach the TUI.
///
/// Returns:
/// - `Some(content)` for a file tracked in `HEAD`,
/// - `Some(String::new())` for an untracked, non-ignored file (its lines all
///   show as added against an empty original),
/// - `None` when the path is outside a repo, gitignored, or unreadable.
///
/// The path is canonicalized first so `strip_prefix` matches git's canonical
/// repository root even when the caller holds a symlinked path.
pub(crate) fn head_file_content(file_path: &Path) -> Option<String> {
    let file_path = dunce::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let dir = file_path.parent().unwrap_or_else(|| Path::new("/"));

    let root = git_command_stdout(dir, &["rev-parse", "--show-toplevel"])?;
    let root = path_from_git(dir, &root);
    let root = root.as_path();
    // `/`-separated, as git names files on every system.
    let relative = file_path
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let head_ref = format!("HEAD:{relative}");

    let show = hardened_git(root, &["show", &head_ref]).output().ok()?;
    if show.status.success() {
        return String::from_utf8(show.stdout).ok();
    }

    // Not in HEAD: gitignored → no diff; otherwise a new file → empty original.
    let ignored = hardened_git(root, &["check-ignore", "-q", "--", &relative])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ignored {
        None
    } else {
        Some(String::new())
    }
}

/// `path` as a pathspec that matches that file alone: git reads `*`, `?`
/// and `[` in a plain pathspec as a pattern, so `f*.txt` would also name
/// `f1.txt`. Relative to the command's directory, or absolute.
pub fn literal_pathspec(path: &Path) -> String {
    format!(":(literal){}", path.to_string_lossy())
}

/// Run a simple git operation, returning Ok(()) on success or error message on failure.
pub(crate) fn run_git_simple(repo: &Path, args: &[&str], error_msg: &str) -> Result<(), String> {
    match git_command(repo, args) {
        Some(_) => Ok(()),
        None => Err(error_msg.to_string()),
    }
}

/// Run a git command capturing stderr for detailed error messages.
pub fn run_git_with_stderr(repo: &Path, args: &[&str], op_name: &str) -> Result<(), String> {
    let output = hardened_git(repo, args)
        .output()
        .map_err(|e| format!("Failed to run git {}: {}", op_name, e))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("{} failed: {}", op_name, stderr.trim()))
    }
}

/// Run a git command that reads `input` on stdin, returning its stdout, or
/// git's own words on failure.
pub(crate) fn run_git_with_input(
    repo: &Path,
    args: &[&str],
    input: &[u8],
) -> Result<Vec<u8>, String> {
    run_with_input(hardened_git(repo, args), args, Some(input))
}

/// Run `cmd`, a git command for `args`, feeding it `input` when given;
/// its stdout, or git's own words on failure.
pub(crate) fn run_with_input(
    mut cmd: Command,
    args: &[&str],
    input: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let Some(input) = input else {
        let output = cmd
            .output()
            .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
        return if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        };
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
    // Written from a thread: a large input would otherwise fill the pipe
    // while git, writing its own output, waits for us to read it.
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child
        .wait_with_output()
        .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
    let _ = writer.join();
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{network_command, SshAuth};
    use std::ffi::OsStr;
    use std::path::Path;

    #[test]
    fn diff_commands_get_no_ext_diff_and_no_textconv_after_the_subcommand() {
        use super::{untrusted_repo_args, UNTRUSTED_REPO_GLOBALS};
        // Not a repository: no overrides of its own.
        let dir = tempfile::tempdir().unwrap();
        let args = |args: &[&str]| {
            let all = untrusted_repo_args(dir.path(), args);
            assert_eq!(all[..UNTRUSTED_REPO_GLOBALS.len()], *UNTRUSTED_REPO_GLOBALS);
            all[UNTRUSTED_REPO_GLOBALS.len()..].join(" ")
        };
        assert_eq!(
            args(&["diff", "--cached", "--", "a b"]),
            "diff --no-ext-diff --no-textconv --ignore-submodules=dirty --cached -- a b"
        );
        assert_eq!(
            args(&["show", "HEAD:x"]),
            "show --no-ext-diff --no-textconv HEAD:x"
        );
        assert_eq!(args(&["log", "-1"]), "log --no-ext-diff --no-textconv -1");
        assert_eq!(
            args(&["blame", "--porcelain", "--", "f"]),
            "blame --no-textconv --porcelain -- f"
        );
        assert_eq!(
            args(&["stash", "show", "-p", "stash@{0}"]),
            "stash show --no-ext-diff --no-textconv -p stash@{0}"
        );
        assert_eq!(args(&["stash", "pop"]), "stash pop");
        // git's own options come before the subcommand.
        assert_eq!(
            args(&["-c", "core.quotepath=false", "status", "--porcelain=v1"]),
            "-c core.quotepath=false status --ignore-submodules=dirty --porcelain=v1"
        );
        assert_eq!(
            args(&["-c", "a=b", "--literal-pathspecs", "diff", "x"]),
            "-c a=b --literal-pathspecs diff --no-ext-diff --no-textconv \
             --ignore-submodules=dirty x"
        );
        assert_eq!(args(&[]), "");
    }

    #[test]
    fn program_keys_are_filters_merge_drivers_and_the_signing_program() {
        use super::is_program_key;
        for key in [
            "filter.lfs.clean",
            "filter.lfs.smudge",
            "filter.a.b.process",
            "merge.mine.driver",
            "gpg.program",
            "gpg.ssh.program",
            "gpg.ssh.defaultkeycommand",
            "hook.Lint.command",
            "hook.a.b.command",
        ] {
            assert!(is_program_key(key), "{key}");
        }
        for key in [
            "filter.lfs.required",
            "merge.conflictstyle",
            "merge.mine.name",
            "gpg.format",
            "gpg.ssh.allowedsignersfile",
            "hook.command",
            "hook.Lint.event",
            "core.fsmonitor",
            "user.name",
            "nodot",
        ] {
            assert!(!is_program_key(key), "{key}");
        }
    }

    /// A repository whose configuration names a program everywhere git
    /// would run one. Looking at it, and working in it, must run none.
    #[cfg(unix)]
    #[test]
    fn a_hostile_repository_runs_no_program_of_its_own() {
        use super::{git_command, git_command_stdout, hardened_git, run_git_with_stderr};
        use std::os::unix::fs::PermissionsExt as _;
        use termide_test_support::git;

        let outside = tempfile::tempdir().unwrap();
        let marker = outside.path().join("ran");
        // The program: leaves a mark, then passes its input on, so that as
        // a filter or a textconv it works and git carries on.
        let program = outside.path().join("program");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\necho \"$0 $*\" >> '{}'\nif [ -f \"$1\" ]; then cat \"$1\"; else cat; fi\n",
                marker.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let program = program.to_str().unwrap();

        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        git(repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("b.bin"), "one\n").unwrap();
        std::fs::write(
            repo.join(".gitattributes"),
            "*.txt filter=mine diff=mine merge=mine\n*.bin diff=other\n",
        )
        .unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-q", "-m", "one"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        std::fs::write(repo.join("b.bin"), "two\n").unwrap();

        // The hooks directory git uses by default, and one named in the
        // configuration.
        let hooks = outside.path().join("hooks");
        std::fs::create_dir(&hooks).unwrap();
        for dir in [hooks.as_path(), &repo.join(".git/hooks")] {
            for hook in [
                "post-index-change",
                "pre-commit",
                "post-commit",
                "post-checkout",
                "reference-transaction",
                "prepare-commit-msg",
                "commit-msg",
            ] {
                std::fs::copy(program, dir.join(hook)).unwrap();
            }
        }
        for (key, value) in [
            ("core.fsmonitor", program),
            ("core.hooksPath", hooks.to_str().unwrap()),
            ("core.pager", program),
            ("core.editor", program),
            ("sequence.editor", program),
            ("diff.external", program),
            ("diff.mine.textconv", program),
            ("diff.other.command", program),
            ("filter.mine.clean", program),
            ("filter.mine.smudge", program),
            ("merge.mine.driver", program),
            ("gpg.program", program),
            ("log.showSignature", "true"),
        ] {
            git(repo, &["config", key, value]);
        }

        // The set-up is hostile for real: plain git does run the program.
        let plain = std::process::Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(plain.status.success());
        assert!(
            marker.exists(),
            "plain git ran nothing: the test proves nothing"
        );
        std::fs::remove_file(&marker).unwrap();

        let ran = || std::fs::read_to_string(&marker).unwrap_or_default();
        let ok = |args: &[&str]| {
            let out = git_command(repo, args);
            assert_eq!(ran(), "", "git {args:?} ran a program of the repository's");
            out.unwrap_or_else(|| panic!("git {args:?} failed"))
        };

        // Looking.
        let status = ok(&["-c", "core.quotepath=false", "status", "--porcelain=v1"]);
        assert_eq!(
            String::from_utf8_lossy(&status.stdout),
            " M a.txt\n M b.bin\n"
        );
        let diff = String::from_utf8(ok(&["diff"]).stdout).unwrap();
        assert!(diff.contains("-one\n+two\n"), "a real diff: {diff}");
        ok(&["diff", "--cached", "--name-status", "-z"]);
        ok(&["diff", "--numstat", "--", "a.txt"]);
        ok(&["log", "-1", "-p"]);
        ok(&["show", "HEAD"]);
        ok(&["show", "--stat", "--patch", "HEAD"]);
        ok(&["show", "HEAD:a.txt"]);
        ok(&["diff-tree", "--no-commit-id", "-r", "HEAD"]);
        ok(&["blame", "--porcelain", "--", "a.txt"]);
        ok(&["hash-object", "a.txt"]);
        ok(&["ls-files", "-s"]);
        assert!(git_command_stdout(repo, &["rev-parse", "--show-toplevel"]).is_some());

        // Working: stage, stash and back, commit, discard, switch branch.
        ok(&["add", "--", "a.txt"]);
        ok(&["stash", "push", "-m", "kept"]);
        ok(&["stash", "show", "-p", "stash@{0}"]);
        ok(&["stash", "show", "--name-only", "stash@{0}"]);
        ok(&["stash", "pop"]);
        // An identity for the commit, as the test helpers give one.
        let commit = hardened_git(
            repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "two",
                "--",
                "a.txt",
            ],
        )
        .output()
        .unwrap();
        assert!(
            commit.status.success(),
            "{}",
            String::from_utf8_lossy(&commit.stderr)
        );
        assert_eq!(ran(), "", "git commit ran a program of the repository's");
        // Without a message the editor is asked for one: it is not the
        // repository's, and the commit ends for want of a message.
        std::fs::write(repo.join("a.txt"), "three\n").unwrap();
        let unsaid = hardened_git(
            repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-a",
            ],
        )
        .output()
        .unwrap();
        assert!(!unsaid.status.success());
        assert_eq!(ran(), "", "the repository's editor ran");
        ok(&["checkout", "--", "."]);
        ok(&["checkout", "-q", "-b", "side"]);
        ok(&["reset", "-q", "--hard", "HEAD"]);
        run_git_with_stderr(repo, &["checkout", "-q", "main"], "checkout").unwrap();
        assert_eq!(ran(), "");
    }

    /// What is overridden is what the repository's own configuration sets,
    /// read again once the answer kept for a directory has aged.
    #[cfg(unix)]
    #[test]
    fn only_the_repositorys_own_program_settings_are_overridden() {
        use super::untrusted_repo_args;
        use termide_test_support::git;

        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "user.name", "t"]);
        assert!(
            !untrusted_repo_args(repo, &["status"])
                .iter()
                .any(|a| a.starts_with("filter.")),
            "nothing to override in a plain repository"
        );
        git(repo, &["config", "filter.mine.clean", "cat"]);
        git(repo, &["config", "merge.mine.driver", "true"]);
        // Past the two seconds the answer for a directory is kept.
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let args = untrusted_repo_args(repo, &["status"]);
        assert!(args.contains(&"filter.mine.clean=".to_string()), "{args:?}");
        assert!(args.contains(&"merge.mine.driver=".to_string()), "{args:?}");
        assert!(!args.iter().any(|a| a.starts_with("user.")), "{args:?}");
    }

    // A network git command must never be able to prompt on the controlling
    // terminal (issue: SSH passphrase prompt drawn over the TUI). Verify the
    // hardening env is in place.
    #[test]
    fn network_command_disables_interactive_prompts() {
        let cmd = network_command(Path::new("/tmp"), &["fetch", "origin"], SshAuth::Batch);

        let mut terminal_prompt = None;
        let mut ssh_command = None;
        let mut locale = None;
        for (k, v) in cmd.get_envs() {
            if k == OsStr::new("GIT_TERMINAL_PROMPT") {
                terminal_prompt = v.map(|s| s.to_string_lossy().into_owned());
            } else if k == OsStr::new("GIT_SSH_COMMAND") {
                ssh_command = v.map(|s| s.to_string_lossy().into_owned());
            } else if k == OsStr::new("LC_ALL") {
                locale = v.map(|s| s.to_string_lossy().into_owned());
            }
        }

        assert_eq!(terminal_prompt.as_deref(), Some("0"));
        // The vault recognises credential failures by git's English wording.
        assert_eq!(locale.as_deref(), Some("C"));
        assert!(
            ssh_command
                .as_deref()
                .unwrap_or("")
                .contains("BatchMode=yes"),
            "GIT_SSH_COMMAND must run ssh in BatchMode, got {ssh_command:?}"
        );

        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, vec!["fetch", "origin"]);
    }

    // Askpass mode must point ssh at the helper (not /dev/tty) and not run in
    // BatchMode, so the supplied passphrase is actually used.
    #[test]
    fn network_command_askpass_uses_helper() {
        let cmd = network_command(
            Path::new("/tmp"),
            &["fetch"],
            SshAuth::Askpass {
                helper: Path::new("/usr/bin/termide"),
                secret_file: Path::new("/run/secret"),
                username: Some("me"),
            },
        );
        let mut user = None;
        let mut askpass = None;
        let mut require = None;
        let mut secret = None;
        let mut ssh_cmd = None;
        for (k, v) in cmd.get_envs() {
            match k.to_string_lossy().as_ref() {
                "SSH_ASKPASS" => askpass = v.map(|s| s.to_string_lossy().into_owned()),
                "SSH_ASKPASS_REQUIRE" => require = v.map(|s| s.to_string_lossy().into_owned()),
                "TERMIDE_ASKPASS_FILE" => secret = v.map(|s| s.to_string_lossy().into_owned()),
                "GIT_SSH_COMMAND" => ssh_cmd = v.map(|s| s.to_string_lossy().into_owned()),
                "TERMIDE_ASKPASS_USER" => user = v.map(|s| s.to_string_lossy().into_owned()),
                _ => {}
            }
        }
        assert_eq!(askpass.as_deref(), Some("/usr/bin/termide"));
        assert_eq!(require.as_deref(), Some("force"));
        assert_eq!(secret.as_deref(), Some("/run/secret"));
        assert_eq!(user.as_deref(), Some("me"));
        // Must NOT force BatchMode in askpass mode (that would suppress the helper).
        assert!(
            ssh_cmd.is_none(),
            "askpass mode must not set BatchMode ssh command"
        );
    }
}
