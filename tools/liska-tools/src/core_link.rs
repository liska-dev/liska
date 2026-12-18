//! The client side of `tools/CORE_CONTRACT.md`: how a tool asks the Liska
//! core to open something in the neighbouring pane.
//!
//! Tools never open the core's socket. Inside Liska they run the core's CLI
//! (`$LISKA_BIN_PATH open --from-pane $LISKA_PANE_ID ...`), detached and
//! without a shell, and never wait for it on the event loop. Outside Liska
//! the tool replaces itself with `liska-tools edit|view|diff ...` in the same
//! terminal: [`open`] records that command, the tool quits, and `main` calls
//! [`exec_pending`] once the terminal is restored.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// What the core is asked to do with the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Open with the user's editor rule (SPEC 6.3).
    Edit,
    /// Render in `liska view`.
    Preview,
    /// Show the git diff of the path.
    Diff,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Edit => "edit",
            Kind::Preview => "preview",
            Kind::Diff => "diff",
        }
    }

    /// The `liska-tools` subcommand that shows this kind outside Liska.
    fn subcommand(self) -> &'static str {
        match self {
            Kind::Edit => "edit",
            Kind::Preview => "view",
            Kind::Diff => "diff",
        }
    }
}

/// One "open" request. `path` should be absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub path: PathBuf,
    pub kind: Kind,
    /// `--line N`: only meaningful for [`Kind::Edit`].
    pub line: Option<u32>,
    /// `--staged`: only meaningful for [`Kind::Diff`].
    pub staged: bool,
}

impl Open {
    pub fn new(path: impl Into<PathBuf>, kind: Kind) -> Self {
        Self {
            path: path.into(),
            kind,
            line: None,
            staged: false,
        }
    }

    pub fn staged(mut self, staged: bool) -> Self {
        self.staged = staged;
        self
    }

    pub fn line(mut self, line: Option<u32>) -> Self {
        self.line = line;
        self
    }
}

/// The two variables that say the tool runs in a Liska pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    pub bin: Option<OsString>,
    pub pane: Option<OsString>,
}

impl Env {
    pub fn from_process() -> Self {
        let var = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        Self {
            bin: var("LISKA_BIN_PATH"),
            pane: var("LISKA_PANE_ID"),
        }
    }
}

/// How a request is carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Inside Liska: run this program with these arguments.
    Core {
        program: OsString,
        args: Vec<OsString>,
    },
    /// Outside Liska: replace this process with `liska-tools <args>`.
    Replace { args: Vec<OsString> },
}

/// What [`open`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The core was asked; the tool carries on.
    Sent,
    /// Outside Liska: the tool must quit now, and `main` then runs
    /// [`exec_pending`].
    ReplaceSelf,
}

/// The command for `request` under `env`. Pure: runs nothing.
pub fn plan(env: &Env, request: &Open) -> Plan {
    let line = request
        .line
        .filter(|_| request.kind == Kind::Edit)
        .map(|n| n.to_string());
    let staged = request.staged && request.kind == Kind::Diff;
    match (&env.bin, &env.pane) {
        (Some(bin), Some(pane)) => {
            let mut args: Vec<OsString> = vec!["open".into(), "--from-pane".into(), pane.clone()];
            args.extend(["--kind".into(), request.kind.as_str().into()]);
            if let Some(line) = line {
                args.extend(["--line".into(), line.into()]);
            }
            if staged {
                args.push("--staged".into());
            }
            args.push(request.path.clone().into());
            Plan::Core {
                program: bin.clone(),
                args,
            }
        }
        _ => {
            let mut args: Vec<OsString> = vec![request.kind.subcommand().into()];
            if let Some(line) = line {
                args.extend(["--line".into(), line.into()]);
            }
            if staged {
                args.push("--staged".into());
            }
            // The path may start with `-`.
            args.push("--".into());
            args.push(request.path.clone().into());
            Plan::Replace { args }
        }
    }
}

/// The `liska-tools` arguments waiting for [`exec_pending`].
static PENDING: Mutex<Option<Vec<OsString>>> = Mutex::new(None);

/// Ask for `request` to be opened. Never blocks: inside Liska the core's CLI
/// is spawned detached and reaped on a thread of its own.
pub fn open(request: &Open) -> std::io::Result<Outcome> {
    match plan(&Env::from_process(), request) {
        Plan::Core { program, args } => {
            let mut child = Command::new(program)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(Outcome::Sent)
        }
        Plan::Replace { args } => {
            *PENDING.lock().unwrap_or_else(|p| p.into_inner()) = Some(args);
            Ok(Outcome::ReplaceSelf)
        }
    }
}

/// The replacement recorded by [`open`], if any, taking it.
pub fn take_pending() -> Option<Vec<OsString>> {
    PENDING.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// Outside Liska, after the tool has quit and the terminal is restored:
/// become the tool recorded by [`open`]. Returns only when there was nothing
/// recorded (`Ok`) or the replacement could not be started.
pub fn exec_pending() -> std::io::Result<()> {
    let Some(args) = take_pending() else {
        return Ok(());
    };
    let exe = std::env::current_exe()?;
    let mut command = Command::new(exe);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec())
    }
    #[cfg(not(unix))]
    {
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside() -> Env {
        Env {
            bin: Some("/opt/liska/liska".into()),
            pane: Some("p7".into()),
        }
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn inside_liska_the_core_cli_is_asked() {
        let request = Open::new("/r/a.rs", Kind::Diff).staged(true);
        let Plan::Core { program, args } = plan(&inside(), &request) else {
            panic!("not the core");
        };
        assert_eq!(program, "/opt/liska/liska");
        assert_eq!(
            strings(&args),
            [
                "open",
                "--from-pane",
                "p7",
                "--kind",
                "diff",
                "--staged",
                "/r/a.rs"
            ]
        );

        let request = Open::new("/r/a.rs", Kind::Edit).line(Some(12)).staged(true);
        let Plan::Core { args, .. } = plan(&inside(), &request) else {
            panic!("not the core");
        };
        assert_eq!(
            strings(&args),
            [
                "open",
                "--from-pane",
                "p7",
                "--kind",
                "edit",
                "--line",
                "12",
                "/r/a.rs"
            ]
        );
    }

    #[test]
    fn outside_liska_the_tool_replaces_itself() {
        for env in [
            Env::default(),
            Env {
                bin: Some("/opt/liska/liska".into()),
                pane: None,
            },
        ] {
            let Plan::Replace { args } = plan(&env, &Open::new("/r/a.md", Kind::Preview)) else {
                panic!("not a replacement");
            };
            assert_eq!(strings(&args), ["view", "--", "/r/a.md"]);
            let request = Open::new("/r/a.rs", Kind::Diff).staged(true);
            let Plan::Replace { args } = plan(&env, &request) else {
                panic!("not a replacement");
            };
            assert_eq!(strings(&args), ["diff", "--staged", "--", "/r/a.rs"]);
            let Plan::Replace { args } = plan(&env, &Open::new("/r/a.rs", Kind::Edit)) else {
                panic!("not a replacement");
            };
            assert_eq!(strings(&args), ["edit", "--", "/r/a.rs"]);
        }
    }
}
