//! How a tool talks to the Liska core: by running the core's CLI, as
//! `tools/CORE_CONTRACT.md` describes. Tools never open the core's socket.
//!
//! Every command is spawned without a shell and with stdin, stdout and
//! stderr detached. Nothing here waits for a child: [`CoreLink::spawn`] hands
//! the child back to be polled, [`detach`] reaps it on a short-lived thread.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// What "open" should show (`--kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// The user's editor rule (SPEC 6.3).
    Edit,
    /// Rendered in `liska view`.
    Preview,
    /// The git diff of the path; `staged` selects the staged diff.
    Diff { staged: bool },
}

/// A request to open something in the neighbouring pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    pub kind: OpenKind,
    pub line: Option<usize>,
    pub path: PathBuf,
}

/// The core this tool runs under, from the environment the core sets in
/// every pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreLink {
    bin: PathBuf,
    pane: String,
}

impl CoreLink {
    /// `None` outside Liska: `LISKA_BIN_PATH` or `LISKA_PANE_ID` is missing.
    pub fn from_env() -> Option<Self> {
        Self::from_values(
            std::env::var_os("LISKA_BIN_PATH"),
            std::env::var("LISKA_PANE_ID").ok(),
        )
    }

    pub fn from_values(bin: Option<OsString>, pane: Option<String>) -> Option<Self> {
        let bin = bin.filter(|b| !b.is_empty())?;
        let pane = pane.filter(|p| !p.is_empty())?;
        Some(Self {
            bin: PathBuf::from(bin),
            pane,
        })
    }

    /// `liska open --from-pane <id> [--kind ..] [--line N] [--staged] <path>`.
    pub fn open_args(&self, request: &OpenRequest) -> Vec<OsString> {
        let mut args: Vec<OsString> =
            vec!["open".into(), "--from-pane".into(), (&self.pane).into()];
        let (kind, staged) = match request.kind {
            OpenKind::Edit => ("edit", false),
            OpenKind::Preview => ("preview", false),
            OpenKind::Diff { staged } => ("diff", staged),
        };
        args.extend(["--kind".into(), kind.into()]);
        if let Some(line) = request.line {
            args.extend(["--line".into(), line.to_string().into()]);
        }
        if staged {
            args.push("--staged".into());
        }
        args.push(request.path.clone().into());
        args
    }

    /// `liska tool-state --pane <id> --dirty true|false`.
    pub fn dirty_args(&self, dirty: bool) -> Vec<OsString> {
        vec![
            "tool-state".into(),
            "--pane".into(),
            (&self.pane).into(),
            "--dirty".into(),
            if dirty { "true" } else { "false" }.into(),
        ]
    }

    /// Start the core's CLI with `args`. Returns at once; the caller polls
    /// the child with `try_wait` or hands it to [`detach`].
    pub fn spawn(&self, args: &[OsString]) -> io::Result<Child> {
        Command::new(&self.bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }

    /// Ask the core to open `request` in the neighbouring pane.
    pub fn open(&self, request: &OpenRequest) -> io::Result<()> {
        self.spawn(&self.open_args(request)).map(detach)
    }

    /// Tell the core whether this pane holds unsaved changes, without
    /// keeping track of the child.
    pub fn report_dirty(&self, dirty: bool) -> io::Result<()> {
        self.spawn(&self.dirty_args(dirty)).map(detach)
    }
}

/// Reap `child` when it ends, off the event loop.
pub fn detach(mut child: Child) {
    let _ = std::thread::Builder::new()
        .name("core-link-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

/// Outside Liska, "open" replaces the current tool in the same terminal:
/// the arguments `liska-tools` is run with again.
pub fn fallback_args(request: &OpenRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    match request.kind {
        OpenKind::Edit => {
            args.push("edit".into());
            if let Some(line) = request.line {
                args.extend(["--line".into(), line.to_string().into()]);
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
    args.push(request.path.clone().into());
    args
}

/// Replace this process with `liska-tools <fallback_args>`. The caller
/// leaves raw mode and the alternate screen first. Only returns on failure.
pub fn exec_fallback(request: &OpenRequest) -> io::Error {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => return e,
    };
    exec(&exe, &fallback_args(request))
}

#[cfg(unix)]
fn exec(exe: &Path, args: &[OsString]) -> io::Error {
    use std::os::unix::process::CommandExt;
    Command::new(exe).args(args).exec()
}

#[cfg(not(unix))]
fn exec(exe: &Path, args: &[OsString]) -> io::Error {
    // No exec on Windows: run the tool as a child and leave with its status.
    match Command::new(exe).args(args).status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: Vec<OsString>) -> Vec<String> {
        args.into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn link() -> CoreLink {
        CoreLink::from_values(Some("/opt/liska".into()), Some("p7".into())).unwrap()
    }

    #[test]
    fn outside_liska_there_is_no_link() {
        assert!(CoreLink::from_values(None, Some("p7".into())).is_none());
        assert!(CoreLink::from_values(Some("/opt/liska".into()), None).is_none());
        assert!(CoreLink::from_values(Some("".into()), Some("p7".into())).is_none());
    }

    #[test]
    fn commands_are_spelled_as_the_contract_says() {
        let link = link();
        assert_eq!(
            strings(link.dirty_args(true)),
            ["tool-state", "--pane", "p7", "--dirty", "true"]
        );
        assert_eq!(
            strings(link.dirty_args(false)),
            ["tool-state", "--pane", "p7", "--dirty", "false"]
        );
        let request = OpenRequest {
            kind: OpenKind::Edit,
            line: Some(12),
            path: "/w/a.rs".into(),
        };
        assert_eq!(
            strings(link.open_args(&request)),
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
        let request = OpenRequest {
            kind: OpenKind::Diff { staged: true },
            line: None,
            path: "/w/a.rs".into(),
        };
        assert_eq!(
            strings(link.open_args(&request)),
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
    fn the_fallback_reruns_the_matching_tool() {
        let request = |kind, line| OpenRequest {
            kind,
            line,
            path: "/w/a.md".into(),
        };
        assert_eq!(
            strings(fallback_args(&request(OpenKind::Edit, Some(3)))),
            ["edit", "--line", "3", "/w/a.md"]
        );
        assert_eq!(
            strings(fallback_args(&request(OpenKind::Preview, Some(3)))),
            ["view", "/w/a.md"]
        );
        assert_eq!(
            strings(fallback_args(&request(
                OpenKind::Diff { staged: true },
                None
            ))),
            ["diff", "--staged", "/w/a.md"]
        );
    }
}
