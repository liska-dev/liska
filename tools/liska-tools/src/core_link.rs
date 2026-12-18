//! How a tool asks the Liska core to open something: the client side of
//! `tools/CORE_CONTRACT.md`.
//!
//! Inside Liska (`LISKA_BIN_PATH` and `LISKA_PANE_ID` set) a request runs
//! `$LISKA_BIN_PATH open --from-pane $LISKA_PANE_ID ...` without a shell,
//! detached, and is reaped on a background thread. Outside Liska the request
//! becomes a replacement command line for this process (`liska-tools
//! edit|view|diff ...`): [`open`] records it and answers
//! [`Opened::ReplacePending`], the tool quits, and `main` calls
//! [`exec_pending`] once the terminal has been restored.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// What to open a path as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// With the user's editor rule (SPEC 6.3).
    Edit,
    /// Rendered in `liska view`.
    Preview,
    /// The git diff of the path; `staged` selects the staged diff.
    Diff { staged: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    pub path: PathBuf,
    pub kind: OpenKind,
    /// 1-based line to put the cursor on (edit only).
    pub line: Option<usize>,
}

impl OpenRequest {
    pub fn new(path: impl Into<PathBuf>, kind: OpenKind) -> Self {
        Self {
            path: path.into(),
            kind,
            line: None,
        }
    }
}

/// What [`open`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// The core was asked; the tool carries on.
    InCore,
    /// Outside Liska: the tool must quit, and `main` then replaces the
    /// process through [`exec_pending`].
    ReplacePending,
}

/// The core's CLI and this pane's id, when running inside Liska.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Core {
    pub bin: PathBuf,
    pub pane: OsString,
}

impl Core {
    pub fn from_env() -> Option<Self> {
        let bin = std::env::var_os("LISKA_BIN_PATH").filter(|v| !v.is_empty())?;
        let pane = std::env::var_os("LISKA_PANE_ID").filter(|v| !v.is_empty())?;
        Some(Self {
            bin: PathBuf::from(bin),
            pane,
        })
    }
}

/// The arguments after `$LISKA_BIN_PATH` for `request`.
pub fn core_args(pane: &OsString, request: &OpenRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["open".into(), "--from-pane".into(), pane.clone()];
    args.push("--kind".into());
    args.push(
        match request.kind {
            OpenKind::Edit => "edit",
            OpenKind::Preview => "preview",
            OpenKind::Diff { .. } => "diff",
        }
        .into(),
    );
    if let Some(line) = request.line {
        args.push("--line".into());
        args.push(line.to_string().into());
    }
    if matches!(request.kind, OpenKind::Diff { staged: true }) {
        args.push("--staged".into());
    }
    args.push(request.path.clone().into_os_string());
    args
}

/// The `liska-tools` arguments that show `request` in this terminal.
pub fn fallback_args(request: &OpenRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    match request.kind {
        OpenKind::Edit => {
            args.push("edit".into());
            if let Some(line) = request.line {
                args.push("--line".into());
                args.push(line.to_string().into());
            }
        }
        OpenKind::Preview => args.push("view".into()),
        OpenKind::Diff { staged } => {
            args.push("diff".into());
            if staged {
                args.push("--staged".into());
            }
        }
    }
    args.push("--".into());
    args.push(request.path.clone().into_os_string());
    args
}

/// Run a core command detached; a thread reaps it so the caller never waits.
fn spawn_detached(bin: &Path, args: &[OsString]) -> io::Result<()> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

static PENDING: Mutex<Option<Vec<OsString>>> = Mutex::new(None);

/// Ask for `request` to be opened: by the core when inside Liska, otherwise
/// by replacing this tool once it has quit.
pub fn open(request: &OpenRequest) -> io::Result<Opened> {
    open_with(Core::from_env().as_ref(), request)
}

/// [`open`] with the environment given, for tests.
pub fn open_with(core: Option<&Core>, request: &OpenRequest) -> io::Result<Opened> {
    match core {
        Some(core) => {
            spawn_detached(&core.bin, &core_args(&core.pane, request))?;
            Ok(Opened::InCore)
        }
        None => {
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(fallback_args(request));
            Ok(Opened::ReplacePending)
        }
    }
}

/// Tell the core whether this pane has unsaved changes. Nothing outside
/// Liska.
pub fn report_dirty(dirty: bool) -> io::Result<()> {
    let Some(core) = Core::from_env() else {
        return Ok(());
    };
    let args: Vec<OsString> = vec![
        "tool-state".into(),
        "--pane".into(),
        core.pane.clone(),
        "--dirty".into(),
        if dirty { "true" } else { "false" }.into(),
    ];
    spawn_detached(&core.bin, &args)
}

/// The replacement command line recorded by [`open`] outside Liska, taken.
pub fn take_pending() -> Option<Vec<OsString>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Replace this process with the pending `liska-tools ...` command, if any.
/// Call after the terminal has been restored. Returns only when nothing was
/// pending (`Ok`) or the replacement could not start.
pub fn exec_pending() -> io::Result<()> {
    let Some(args) = take_pending() else {
        return Ok(());
    };
    let exe = std::env::current_exe()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(Command::new(exe).args(args).exec())
    }
    #[cfg(not(unix))]
    {
        let status = Command::new(exe).args(args).status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn core_command_lines_follow_the_contract() {
        let pane: OsString = "p7".into();
        let mut edit = OpenRequest::new("/w/a.rs", OpenKind::Edit);
        assert_eq!(
            strings(&core_args(&pane, &edit)),
            ["open", "--from-pane", "p7", "--kind", "edit", "/w/a.rs"]
        );
        edit.line = Some(12);
        assert_eq!(
            strings(&core_args(&pane, &edit)),
            [
                "open",
                "--from-pane",
                "p7",
                "--kind",
                "edit",
                "--line",
                "12",
                "/w/a.rs"
            ]
        );
        let preview = OpenRequest::new("/w/a.md", OpenKind::Preview);
        assert_eq!(
            strings(&core_args(&pane, &preview)),
            ["open", "--from-pane", "p7", "--kind", "preview", "/w/a.md"]
        );
        let diff = OpenRequest::new("/w/a.rs", OpenKind::Diff { staged: true });
        assert_eq!(
            strings(&core_args(&pane, &diff)),
            [
                "open",
                "--from-pane",
                "p7",
                "--kind",
                "diff",
                "--staged",
                "/w/a.rs"
            ]
        );
    }

    #[test]
    fn fallback_command_lines_name_the_tool() {
        let mut edit = OpenRequest::new("/w/a.rs", OpenKind::Edit);
        edit.line = Some(3);
        assert_eq!(
            strings(&fallback_args(&edit)),
            ["edit", "--line", "3", "--", "/w/a.rs"]
        );
        assert_eq!(
            strings(&fallback_args(&OpenRequest::new(
                "-x.md",
                OpenKind::Preview
            ))),
            ["view", "--", "-x.md"]
        );
        assert_eq!(
            strings(&fallback_args(&OpenRequest::new(
                "a",
                OpenKind::Diff { staged: true }
            ))),
            ["diff", "--staged", "--", "a"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn inside_liska_the_core_cli_is_run_with_the_request() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("args.txt");
        let bin = dir.path().join("liska");
        std::fs::write(
            &bin,
            format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n", out.display()),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let core = Core {
            bin,
            pane: "42".into(),
        };
        let request = OpenRequest::new(dir.path().join("f.txt"), OpenKind::Preview);
        assert_eq!(open_with(Some(&core), &request).unwrap(), Opened::InCore);
        for _ in 0..200 {
            if out.exists() && !std::fs::read_to_string(&out).unwrap().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let text = std::fs::read_to_string(&out).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[..5],
            ["open", "--from-pane", "42", "--kind", "preview"]
        );
        assert!(lines[5].ends_with("f.txt"));
    }
}
