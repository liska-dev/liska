//! How a tool talks to the Liska core: the client side of
//! `tools/CORE_CONTRACT.md`. Tools never open the core's socket; they run
//! the core's CLI.
//!
//! Inside Liska (`LISKA_BIN_PATH` and `LISKA_PANE_ID` set, see [`CoreLink`])
//! a request runs `$LISKA_BIN_PATH open --from-pane $LISKA_PANE_ID ...` or
//! `... tool-state --pane $LISKA_PANE_ID --dirty true|false`, without a
//! shell and with stdin, stdout and stderr detached. Nothing here waits for
//! a child on the event loop: it is reaped on a short-lived thread
//! ([`detach`]) or polled ([`DirtyReport`]).
//!
//! Outside Liska "open" replaces the current tool in the same terminal with
//! `liska-tools edit|view|diff ...`: [`open`] records that command line and
//! answers [`Opened::ReplacePending`], the tool quits, and `main` calls
//! [`exec_pending`] once the terminal has been restored.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long the modified state must hold before the core is told. Typing a
/// letter and undoing it at once tells the core nothing.
pub const DIRTY_DEBOUNCE: Duration = Duration::from_millis(300);

/// How long leaving waits for the core's CLI to take the last report.
const EXIT_REPORT_WAIT: Duration = Duration::from_millis(300);

/// What "open" should show (`--kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// With the user's editor rule (SPEC 6.3).
    Edit,
    /// Rendered in `liska view`.
    Preview,
    /// The git diff of the path; `staged` selects the staged diff.
    Diff { staged: bool },
}

impl OpenKind {
    /// The value of `--kind`.
    fn as_str(self) -> &'static str {
        match self {
            OpenKind::Edit => "edit",
            OpenKind::Preview => "preview",
            OpenKind::Diff { .. } => "diff",
        }
    }

    /// The `liska-tools` subcommand that shows this kind outside Liska.
    fn subcommand(self) -> &'static str {
        match self {
            OpenKind::Edit => "edit",
            OpenKind::Preview => "view",
            OpenKind::Diff { .. } => "diff",
        }
    }

    fn staged(self) -> bool {
        matches!(self, OpenKind::Diff { staged: true })
    }
}

/// A request to open something in the neighbouring pane. `path` should be
/// absolute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    pub path: PathBuf,
    pub kind: OpenKind,
    /// 1-based line to put the cursor on. Only [`OpenKind::Edit`] uses it.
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

    pub fn line(mut self, line: Option<usize>) -> Self {
        self.line = line;
        self
    }

    /// `--line N`, for the one kind that takes it.
    fn line_arg(&self) -> Option<OsString> {
        self.line
            .filter(|_| self.kind == OpenKind::Edit)
            .map(|n| n.to_string().into())
    }
}

/// What [`open`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// The core was asked; the tool carries on.
    InCore,
    /// Outside Liska: the tool must quit now, and `main` then replaces the
    /// process through [`exec_pending`].
    ReplacePending,
}

/// The core this tool runs under: its CLI and this pane's id, from the
/// environment the core sets in every pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreLink {
    pub bin: PathBuf,
    pub pane: OsString,
}

impl CoreLink {
    /// `None` outside Liska: `LISKA_BIN_PATH` or `LISKA_PANE_ID` is missing
    /// or empty.
    pub fn from_env() -> Option<Self> {
        Self::from_values(
            std::env::var_os("LISKA_BIN_PATH"),
            std::env::var_os("LISKA_PANE_ID"),
        )
    }

    pub fn from_values(bin: Option<OsString>, pane: Option<OsString>) -> Option<Self> {
        let bin = bin.filter(|b| !b.is_empty())?;
        let pane = pane.filter(|p| !p.is_empty())?;
        Some(Self {
            bin: PathBuf::from(bin),
            pane,
        })
    }

    /// `open --from-pane <id> --kind .. [--line N] [--staged] <path>`.
    pub fn open_args(&self, request: &OpenRequest) -> Vec<OsString> {
        core_args(&self.pane, request)
    }

    /// `tool-state --pane <id> --dirty true|false`.
    pub fn dirty_args(&self, dirty: bool) -> Vec<OsString> {
        vec![
            "tool-state".into(),
            "--pane".into(),
            self.pane.clone(),
            "--dirty".into(),
            if dirty { "true" } else { "false" }.into(),
        ]
    }

    /// `pane zoom --pane <id> --on|--off`.
    pub fn zoom_args(&self, on: bool) -> Vec<OsString> {
        vec![
            "pane".into(),
            "zoom".into(),
            "--pane".into(),
            self.pane.clone(),
            if on { "--on" } else { "--off" }.into(),
        ]
    }

    /// Give this pane the whole tab, or only its own place again.
    pub fn zoom(&self, on: bool) -> io::Result<()> {
        self.spawn(&self.zoom_args(on)).map(detach)
    }

    pub fn right_click_args(&self, to_pane: bool) -> Vec<OsString> {
        vec![
            "pane".into(),
            "input".into(),
            "--pane".into(),
            self.pane.clone(),
            "--right-click".into(),
            if to_pane { "pane" } else { "liska" }.into(),
        ]
    }

    /// Send right-clicks inside this pane to the tool, or to Liska's pane
    /// menu again. The frame, and a right-click with a modifier, keep
    /// Liska's menu either way.
    pub fn right_clicks_to_pane(&self, on: bool) -> io::Result<()> {
        self.spawn(&self.right_click_args(on)).map(detach)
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

    /// `pane split --pane <id> --direction down --cwd <dir> --focus`.
    pub fn shell_args(&self, dir: &Path) -> Vec<OsString> {
        vec![
            "pane".into(),
            "split".into(),
            "--pane".into(),
            self.pane.clone(),
            "--direction".into(),
            "down".into(),
            "--cwd".into(),
            dir.as_os_str().to_owned(),
            "--focus".into(),
        ]
    }

    /// Open a shell pane below this one in `dir`, and run `command` in it:
    /// for git to ask there what it cannot ask a tool. On a thread of its
    /// own, as it waits for the new pane.
    pub fn run_in_shell(&self, dir: &Path, command: &str) -> io::Result<()> {
        let bin = self.bin.clone();
        let split = self.shell_args(dir);
        let command = command.to_string();
        std::thread::Builder::new()
            .name("core-link-shell".into())
            .spawn(move || {
                let Ok(out) = Command::new(&bin)
                    .args(&split)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                else {
                    return;
                };
                let Some(pane) = new_pane_id(&String::from_utf8_lossy(&out.stdout)) else {
                    return;
                };
                let _ = Command::new(&bin)
                    .args(["pane", "run", &pane, &command])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            })
            .map(|_| ())
    }

    /// Ask the core to open `request` in the neighbouring pane.
    pub fn open(&self, request: &OpenRequest) -> io::Result<()> {
        self.spawn(&self.open_args(request)).map(detach)
    }

    /// Tell the core at once whether this pane holds unsaved changes,
    /// without keeping track of the child. An editor uses [`DirtyReport`],
    /// which debounces and keeps the reports in order.
    pub fn report_dirty(&self, dirty: bool) -> io::Result<()> {
        self.spawn(&self.dirty_args(dirty)).map(detach)
    }
}

/// The id of the pane `pane split` made, from its answer
/// (`{"result":{"pane":{"pane_id":"w1:p3",...}}}`).
pub fn new_pane_id(answer: &str) -> Option<String> {
    let at = answer.find("\"pane_id\"")? + "\"pane_id\"".len();
    let rest = answer[at..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let id = &rest[..rest.find('"')?];
    (!id.is_empty()).then(|| id.to_string())
}

/// Reap `child` when it ends, off the event loop.
pub fn detach(mut child: Child) {
    let _ = std::thread::Builder::new()
        .name("core-link-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

/// The arguments after `$LISKA_BIN_PATH` that ask the core for `request`.
pub fn core_args(pane: &OsString, request: &OpenRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["open".into(), "--from-pane".into(), pane.clone()];
    args.extend(["--kind".into(), request.kind.as_str().into()]);
    if let Some(line) = request.line_arg() {
        args.extend(["--line".into(), line]);
    }
    if request.kind.staged() {
        args.push("--staged".into());
    }
    args.push(request.path.clone().into());
    args
}

/// The `liska-tools` arguments that show `request` in this terminal.
pub fn fallback_args(request: &OpenRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![request.kind.subcommand().into()];
    if let Some(line) = request.line_arg() {
        args.extend(["--line".into(), line]);
    }
    if request.kind.staged() {
        args.push("--staged".into());
    }
    // The path may start with `-`.
    args.push("--".into());
    args.push(request.path.clone().into());
    args
}

/// The `liska-tools` arguments waiting for [`exec_pending`].
static PENDING: Mutex<Option<Vec<OsString>>> = Mutex::new(None);

/// Ask for `request` to be opened: by the core when inside Liska, otherwise
/// by replacing this tool once it has quit. Never blocks.
pub fn open(request: &OpenRequest) -> io::Result<Opened> {
    open_with(CoreLink::from_env().as_ref(), request)
}

/// [`open`] with the environment given.
pub fn open_with(link: Option<&CoreLink>, request: &OpenRequest) -> io::Result<Opened> {
    match link {
        Some(link) => {
            link.open(request)?;
            Ok(Opened::InCore)
        }
        None => {
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(fallback_args(request));
            Ok(Opened::ReplacePending)
        }
    }
}

/// Tell the core at once whether this pane has unsaved changes. Nothing
/// outside Liska.
pub fn report_dirty(dirty: bool) -> io::Result<()> {
    match CoreLink::from_env() {
        Some(link) => link.report_dirty(dirty),
        None => Ok(()),
    }
}

/// The replacement command line recorded by [`open`] outside Liska, taken.
pub fn take_pending() -> Option<Vec<OsString>> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Outside Liska, after the tool has quit and the terminal is restored:
/// become the tool recorded by [`open`]. Returns only when nothing was
/// recorded (`Ok`) or the replacement could not be started.
pub fn exec_pending() -> io::Result<()> {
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
        // No exec on Windows: run the tool as a child and leave with its
        // status.
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

/// Tells the core whether the pane holds unsaved changes
/// (`tool-state --dirty`): only once the state has held for
/// [`DIRTY_DEBOUNCE`], one CLI run at a time so reports arrive in order,
/// and never waiting for it on the event loop.
pub struct DirtyReport {
    link: Option<CoreLink>,
    /// The last state sent.
    reported: bool,
    /// The state seen on the last poll and since when it has held.
    seen: bool,
    since: Instant,
    /// The report in flight.
    child: Option<Child>,
}

impl DirtyReport {
    /// `link` is `None` outside Liska: nothing is ever run.
    pub fn new(link: Option<CoreLink>) -> Self {
        Self {
            link,
            reported: false,
            seen: false,
            since: Instant::now(),
            child: None,
        }
    }

    fn running(&mut self) -> bool {
        match self.child.as_mut().map(Child::try_wait) {
            Some(Ok(None)) => true,
            _ => {
                self.child = None;
                false
            }
        }
    }

    fn send(&mut self, dirty: bool) {
        let Some(link) = &self.link else { return };
        // A core that cannot be run is not worth a message per keystroke:
        // the state counts as sent either way.
        self.child = link.spawn(&link.dirty_args(dirty)).ok();
        self.reported = dirty;
    }

    /// Call on every tick with the current modified state.
    pub fn poll(&mut self, dirty: bool) {
        if self.link.is_none() {
            return;
        }
        if dirty != self.seen {
            self.seen = dirty;
            self.since = Instant::now();
        }
        // Asked every time, so that a report that has ended is reaped.
        let running = self.running();
        if dirty == self.reported || self.since.elapsed() < DIRTY_DEBOUNCE || running {
            return;
        }
        self.send(dirty);
    }

    /// On the way out: the pane holds nothing unsaved any more. Waits at
    /// most twice [`EXIT_REPORT_WAIT`].
    pub fn finish(&mut self) {
        if self.link.is_none() {
            return;
        }
        // Reports must arrive in order, so let the one in flight land.
        self.wait(EXIT_REPORT_WAIT);
        self.send(false);
        self.wait(EXIT_REPORT_WAIT);
    }

    fn wait(&mut self, limit: Duration) {
        let start = Instant::now();
        while self.running() && start.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn zoom_names_this_pane() {
        let link =
            super::CoreLink::from_values(Some("liska".into()), Some("w1:p2".into())).unwrap();
        assert_eq!(
            link.zoom_args(true),
            ["pane", "zoom", "--pane", "w1:p2", "--on"]
        );
        assert_eq!(link.zoom_args(false).last().unwrap(), "--off");
        let pane = link.right_click_args(true);
        assert_eq!(&pane[..2], ["pane", "input"]);
        assert_eq!(pane[4..], ["--right-click", "pane"]);
        assert_eq!(link.right_click_args(false).last().unwrap(), "liska");
    }

    use super::*;

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn link() -> CoreLink {
        CoreLink::from_values(Some("/opt/liska/liska".into()), Some("p7".into())).unwrap()
    }

    /// A stand-in for the core's CLI that appends its arguments, one call a
    /// line, to the file returned.
    #[cfg(unix)]
    fn fake_core(dir: &std::path::Path) -> (CoreLink, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let out = dir.join("calls.txt");
        let bin = dir.join("liska");
        std::fs::write(
            &bin,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n", out.display()),
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = CoreLink {
            bin,
            pane: "42".into(),
        };
        (link, out)
    }

    #[cfg(unix)]
    fn calls(out: &std::path::Path, at_least: usize) -> Vec<String> {
        let read = || -> Vec<String> {
            std::fs::read_to_string(out)
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        };
        for _ in 0..300 {
            if read().len() >= at_least {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        read()
    }

    #[test]
    fn outside_liska_there_is_no_link() {
        assert!(CoreLink::from_values(None, Some("p7".into())).is_none());
        assert!(CoreLink::from_values(Some("/opt/liska".into()), None).is_none());
        assert!(CoreLink::from_values(Some("".into()), Some("p7".into())).is_none());
        assert!(CoreLink::from_values(Some("/opt/liska".into()), Some("".into())).is_none());
    }

    #[test]
    fn commands_are_spelled_as_the_contract_says() {
        let link = link();
        assert_eq!(
            strings(&link.dirty_args(true)),
            ["tool-state", "--pane", "p7", "--dirty", "true"]
        );
        assert_eq!(
            strings(&link.dirty_args(false)),
            ["tool-state", "--pane", "p7", "--dirty", "false"]
        );
        let request = OpenRequest::new("/w/a.rs", OpenKind::Edit).line(Some(12));
        assert_eq!(
            strings(&link.open_args(&request)),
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
        let request = OpenRequest::new("/w/a.rs", OpenKind::Diff { staged: true });
        assert_eq!(
            strings(&link.open_args(&request)),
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
        let diff = OpenRequest::new("/w/a.rs", OpenKind::Diff { staged: false });
        assert_eq!(
            strings(&core_args(&pane, &diff)),
            ["open", "--from-pane", "p7", "--kind", "diff", "/w/a.rs"]
        );
    }

    #[test]
    fn a_line_is_only_passed_to_the_editor() {
        let pane: OsString = "p7".into();
        for kind in [OpenKind::Preview, OpenKind::Diff { staged: false }] {
            let request = OpenRequest::new("/w/a.rs", kind).line(Some(12));
            assert!(!strings(&core_args(&pane, &request)).contains(&"--line".to_owned()));
            assert!(!strings(&fallback_args(&request)).contains(&"--line".to_owned()));
        }
    }

    #[test]
    fn fallback_command_lines_name_the_tool() {
        let edit = OpenRequest::new("/w/a.rs", OpenKind::Edit).line(Some(3));
        assert_eq!(
            strings(&fallback_args(&edit)),
            ["edit", "--line", "3", "--", "/w/a.rs"]
        );
        assert_eq!(
            strings(&fallback_args(&OpenRequest::new("/r/a.rs", OpenKind::Edit))),
            ["edit", "--", "/r/a.rs"]
        );
        // The path may look like an option.
        assert_eq!(
            strings(&fallback_args(&OpenRequest::new(
                "-x.md",
                OpenKind::Preview
            ))),
            ["view", "--", "-x.md"]
        );
        assert_eq!(
            strings(&fallback_args(
                &OpenRequest::new("/w/a.md", OpenKind::Preview).line(Some(3))
            )),
            ["view", "--", "/w/a.md"]
        );
        assert_eq!(
            strings(&fallback_args(&OpenRequest::new(
                "a",
                OpenKind::Diff { staged: true }
            ))),
            ["diff", "--staged", "--", "a"]
        );
        assert_eq!(
            strings(&fallback_args(&OpenRequest::new(
                "a",
                OpenKind::Diff { staged: false }
            ))),
            ["diff", "--", "a"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn inside_liska_the_core_cli_is_run_with_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let (link, out) = fake_core(dir.path());
        let file = dir.path().join("f.txt");
        let request = OpenRequest::new(&file, OpenKind::Preview);
        assert_eq!(open_with(Some(&link), &request).unwrap(), Opened::InCore);
        assert_eq!(
            calls(&out, 1),
            [format!(
                "open --from-pane 42 --kind preview {}",
                file.display()
            )]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_core_that_cannot_be_run_is_an_error_not_a_hang() {
        let link = CoreLink {
            bin: "/nonexistent/liska".into(),
            pane: "42".into(),
        };
        let request = OpenRequest::new("/w/a.rs", OpenKind::Edit);
        assert!(open_with(Some(&link), &request).is_err());
        assert!(link.report_dirty(true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unsaved_state_is_reported_once_it_has_held() {
        let dir = tempfile::tempdir().unwrap();
        let (link, out) = fake_core(dir.path());
        let mut report = DirtyReport::new(Some(link));

        // Modified and back at once: the core hears nothing.
        report.poll(true);
        report.poll(false);
        std::thread::sleep(DIRTY_DEBOUNCE + Duration::from_millis(50));
        report.poll(false);
        assert!(calls(&out, 0).is_empty());

        // Modified and staying so: one report, after the debounce.
        report.poll(true);
        assert!(calls(&out, 0).is_empty());
        std::thread::sleep(DIRTY_DEBOUNCE + Duration::from_millis(50));
        report.poll(true);
        report.poll(true);
        assert_eq!(calls(&out, 1), ["tool-state --pane 42 --dirty true"]);

        // Leaving always ends with "false", after the report in flight.
        report.finish();
        assert_eq!(
            calls(&out, 2),
            [
                "tool-state --pane 42 --dirty true",
                "tool-state --pane 42 --dirty false"
            ]
        );
    }

    #[test]
    fn outside_liska_nothing_is_reported() {
        let mut report = DirtyReport::new(None);
        report.poll(true);
        report.poll(true);
        report.finish();
        assert!(report.child.is_none());
        assert!(!report.reported);
    }

    #[test]
    fn the_new_pane_is_read_from_the_answer() {
        let answer = r#"{"id":"1","result":{"pane":{"pane_id":"w1:p3","focused":true}}}"#;
        assert_eq!(new_pane_id(answer).as_deref(), Some("w1:p3"));
        assert_eq!(new_pane_id("nothing"), None);
    }
}
