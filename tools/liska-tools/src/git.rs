//! `liska-tools git [path]`: the git status pane (SPEC 6.2).
//!
//! termide's `GitStatusPanel` shows the changed-files tree of the repository
//! containing `path` and stages and unstages by itself. This module is what
//! termide's application shell is to that panel:
//!
//! - the answers to its dialogs (commit message, discard confirmation, file
//!   properties), ported from termide's `app/modal/git_handler.rs`. The
//!   panel's `PendingAction` travels through the host as the dialog's token;
//! - the commit and discard commands themselves, run on worker threads;
//! - refresh when the working tree or the index changes ([`RepoWatch`]);
//! - opening: a changed file's diff, or the file itself, is asked of the
//!   Liska core through [`core_link`].
//!
//! Version 1 leaves out push, pull, fetch, the commit log, the all-files
//! diff and stashes (SPEC 6.2, 11). Where the panel still offers one of them
//! the answer is a "not available in Liska" box; nothing here contacts a
//! remote or asks for a credential.
//!
//! Every git command goes through `termide-git`, whose commands are hardened
//! against the repository's own configuration (termide patches 0003, 0005):
//! looking at a repository runs nothing from it.

use std::any::Any;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use liska_git_pane::GitStatusPanel;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use termide_core::{
    CommandResult, GitOperationType, KeyChord, Panel, PanelCommand, PanelEvent, RenderContext,
};
use termide_git as git;
use termide_keyboard::{KeyNormalizer, KeyboardCaps};
use termide_modal::{ActiveModal, InfoActionResult, InfoModal, ModalOutput, ModalResult};
use termide_state::PendingAction;

use liska_git_pane::remote::{self, Failure, Outcome, RemoteOp, RemoteRun};
use liska_git_pane::{
    ops, CommitPlan, DiscardPlan, PaneAction, PaneRequest, UntrackedMode, DISCARD_ALL,
    DISCARD_TRACKED,
};
use termide_modal::{ActionButton, InfoActionModal};

use crate::core_link::{self, OpenKind, OpenRequest, Opened};
use crate::host::watch::RepoWatch;
use crate::host::{Bar, BarItem, HostCtx, QuitKeys, Tool};

/// What stands in for the features version 1 leaves out.
pub const NOT_AVAILABLE: &str = "not available in Liska";

/// A full-pane message: no repository here, or no git. Any key quits.
pub struct MessagePanel {
    title: String,
    lines: Vec<String>,
}

impl MessagePanel {
    pub fn new(title: impl Into<String>, lines: Vec<String>) -> Self {
        Self {
            title: title.into(),
            lines,
        }
    }

    /// "`what`", a blank line, and how to leave.
    fn closing(title: &str, what: String) -> Self {
        Self::new(
            title,
            vec![what, String::new(), "Press any key to close.".into()],
        )
    }
}

impl Panel for MessagePanel {
    fn name(&self) -> &'static str {
        "message"
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        let style = Style::default().fg(ctx.theme.fg);
        for (i, text) in self.lines.iter().enumerate() {
            let y = area.y + 1 + i as u16;
            if y >= area.y + area.height {
                break;
            }
            let width = area.width.saturating_sub(4);
            buf.set_line(area.x + 2, y, &Line::styled(text.as_str(), style), width);
        }
    }

    fn handle_key(&mut self, _chord: KeyChord) -> Vec<PanelEvent> {
        vec![PanelEvent::ClosePanel]
    }
}

/// A folder in no repository: it says so, and offers to make it one.
pub struct InitPanel {
    dir: PathBuf,
    /// Where `[Initialize repository]` was drawn, for the mouse.
    button: Rect,
    /// The user asked for it, with the mouse.
    asked: bool,
}

/// What the button says.
const INIT_BUTTON: &str = "[Initialize repository]";

impl Panel for InitPanel {
    fn name(&self) -> &'static str {
        "git-init"
    }

    fn title(&self) -> String {
        "git".into()
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        let style = Style::default().fg(ctx.theme.fg);
        let quiet = Style::default().fg(ctx.theme.disabled);
        let width = area.width.saturating_sub(4);
        let lines = [
            (
                format!("{} is not in a git repository.", self.dir.display()),
                style,
            ),
            (String::new(), style),
            (INIT_BUTTON.to_string(), style),
            (String::new(), style),
            (
                "i makes it one; any other key closes the pane.".into(),
                quiet,
            ),
        ];
        for (i, (text, style)) in lines.iter().enumerate() {
            let y = area.y + 1 + i as u16;
            if y >= area.y + area.height {
                break;
            }
            buf.set_line(area.x + 2, y, &Line::styled(text.as_str(), *style), width);
            if text == INIT_BUTTON {
                self.button = Rect::new(area.x + 2, y, INIT_BUTTON.len() as u16, 1);
            }
        }
    }

    fn handle_key(&mut self, _chord: KeyChord) -> Vec<PanelEvent> {
        vec![PanelEvent::ClosePanel]
    }

    fn handle_mouse(
        &mut self,
        event: crossterm::event::MouseEvent,
        _panel_area: Rect,
    ) -> Vec<PanelEvent> {
        use crossterm::event::{MouseButton, MouseEventKind};
        let b = self.button;
        if event.kind == MouseEventKind::Down(MouseButton::Left)
            && event.row == b.y
            && event.column >= b.x
            && event.column < b.x + b.width
        {
            self.asked = true;
        }
        Vec::new()
    }
}

enum State {
    Repo(Box<GitStatusPanel>),
    Message(MessagePanel),
    NoRepo(InitPanel),
}

/// The box after an operation with a remote failed; its buttons act in
/// `dir`.
struct FailureToken {
    dir: PathBuf,
    /// The command for a shell pane: `git push`.
    command: String,
    /// What to run again once the user says the repository's own settings
    /// may be used.
    retry: Option<RemoteOp>,
}

/// An operation with a remote running, where, and whether it was started
/// by the clock (`[git] autofetch`): that one is quiet.
struct Running {
    dir: PathBuf,
    run: RemoteRun,
    auto: bool,
}

/// A git command started from a dialog, running on a worker.
struct Job {
    /// `Ok` is the notice for the footer, `Err` the error box's text.
    rx: Receiver<Result<String, String>>,
    /// A commit's message: the box lets it go once the commit is made.
    committed: Option<String>,
    /// What runs once the commit is made: a push or a sync, and where.
    then: Option<(PathBuf, RemoteOp)>,
}

/// `[git]` of Liska's settings file (`LISKA_CONFIG_PATH`), followed while
/// the pane is open: where new files are listed, how often to fetch.
struct GitSettings {
    path: Option<PathBuf>,
    /// When the file was last read; `None` before the first time.
    seen: Option<Option<std::time::SystemTime>>,
}

impl GitSettings {
    fn from_env() -> Self {
        let path = std::env::var_os("LISKA_CONFIG_PATH")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Self { path, seen: None }
    }

    /// Where new files go and how often to fetch, when the file is read for
    /// the first time or changed since.
    fn changed(&mut self) -> Option<(UntrackedMode, Option<Duration>)> {
        let path = self.path.as_ref()?;
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if self.seen == Some(modified) {
            return None;
        }
        self.seen = Some(modified);
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Some((untracked_mode(&text), autofetch(&text)))
    }
}

/// `[git] autofetch`, in minutes: how often the pane fetches by itself.
/// Off when unset, 0 or not a number.
fn autofetch(text: &str) -> Option<Duration> {
    let table: toml::Table = text.parse().unwrap_or_default();
    table
        .get("git")
        .and_then(|git| git.get("autofetch"))
        .and_then(|value| value.as_integer())
        .filter(|minutes| *minutes > 0)
        .map(|minutes| Duration::from_secs(minutes.unsigned_abs().saturating_mul(60)))
}

/// `[git] untracked` of a settings file; mixed when unset or not readable,
/// as Liska's own check reports a wrong value.
fn untracked_mode(text: &str) -> UntrackedMode {
    let table: toml::Table = text.parse().unwrap_or_default();
    match table
        .get("git")
        .and_then(|git| git.get("untracked"))
        .and_then(|value| value.as_str())
    {
        Some("separate") => UntrackedMode::Separate,
        Some("hidden") => UntrackedMode::Hidden,
        _ => UntrackedMode::Mixed,
    }
}

/// How an "open" request is carried out; replaced in tests.
type Opener = Box<dyn FnMut(&OpenRequest) -> io::Result<Opened>>;

pub struct GitTool {
    state: State,
    watch: RepoWatch,
    jobs: Vec<Job>,
    opener: Opener,
    /// The submodule the pane was started in, until the panel lists it,
    /// and when to stop waiting for that.
    wanted: Option<(PathBuf, Instant)>,
    /// Until the first status has landed: the focus then moves from the
    /// repository selector, where the panel starts, to the files.
    focus_files: bool,
    /// Columns this pane has, as last drawn.
    width: u16,
    /// The core, to lend the commit box the whole tab. `None` outside Liska.
    core: Option<core_link::CoreLink>,
    /// The tab was lent and is to be given back.
    zoomed: bool,
    /// Right-clicks inside the pane come to the tool, and go back to Liska
    /// when it ends.
    right_clicks: bool,
    settings: GitSettings,
    /// The operation with a remote running, if any.
    remote: Option<Running>,
    /// The seconds it has run, as last shown on the bar.
    shown_seconds: u64,
    /// `[git] autofetch`, and when the pane last fetched by itself.
    autofetch: Option<Duration>,
    fetched_at: Instant,
    /// What the user asked for while a fetch by the clock ran.
    queued: Option<(PathBuf, RemoteOp)>,
    /// The repositories whose own settings may name a program for git:
    /// the user saw them and said so. Until the pane closes.
    trusted: std::collections::HashSet<PathBuf>,
}

impl Drop for GitTool {
    fn drop(&mut self) {
        // A push or pull does not go on with nobody watching: it is
        // cancelled, and given a moment to end what it started.
        if let Some(running) = &self.remote {
            running.run.cancel();
            let until = Instant::now() + Duration::from_secs(2);
            while running.run.poll().is_none() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // `liska git` typed in a shell gives the pane back to the shell,
        // whose right-clicks are Liska's menu again.
        if self.right_clicks {
            if let Some(core) = &self.core {
                let _ = core.right_clicks_to_pane(false);
            }
        }
    }
}

/// A pane narrower than this is zoomed while the commit box is open.
const COMMIT_WIDTH: u16 = 60;

/// How long the panel's walk is given to find the submodule the pane was
/// started in.
const SUBMODULE_WAIT: Duration = Duration::from_secs(10);

/// How long [`GitTool::open`] waits for the first status, so that the first
/// frame drawn is the complete one rather than an empty "loading" pane. This
/// is before the pane exists: there is no event loop to hold up yet. A
/// repository slower than this opens on the loading pane and fills in.
const FIRST_STATUS_WAIT: Duration = Duration::from_millis(100);

/// A working copy whose `.git` is a file.
enum Nested {
    /// A linked worktree (`git worktree add`).
    Worktree,
    Submodule,
}

fn nested_kind(root: &Path) -> Option<Nested> {
    let text = std::fs::read_to_string(root.join(".git")).ok()?;
    let dir = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let worktree = Path::new(dir)
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "worktrees");
    Some(if worktree {
        Nested::Worktree
    } else {
        Nested::Submodule
    })
}

/// The directory to look for a repository from: `path` itself, or the
/// directory holding it when it is a file.
fn start_dir(path: &Path) -> anyhow::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let meta = std::fs::metadata(&path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    Ok(if meta.is_dir() {
        path
    } else {
        path.parent().map(Path::to_path_buf).unwrap_or(path)
    })
}

impl GitTool {
    /// The status pane for the repository containing `path`. A path that is
    /// in no repository gives a pane that says so; a path that does not
    /// exist is an error.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let dir = start_dir(path)?;
        let mut wanted = None;
        let state = if !git::is_available() {
            State::Message(MessagePanel::closing(
                "git",
                "git is not installed, or not on PATH.".into(),
            ))
        } else if let Some(root) = git::find_repo_root(&dir) {
            let mut panel = GitStatusPanel::new_for_repo(root.clone(), None);
            panel.offer_only_local_actions();
            // The panel opens on the outermost main working copy. Started
            // inside a linked worktree or a submodule, show that one: it is
            // the repository "containing the starting folder".
            match nested_kind(&root) {
                Some(Nested::Worktree) => {
                    if let Some(branch) = git::get_current_branch(&root) {
                        panel.show_branch(&branch);
                    }
                }
                // Selected in `start_steps`, once the panel's walk has
                // found it.
                Some(Nested::Submodule) => {
                    wanted = Some((root, Instant::now() + SUBMODULE_WAIT));
                }
                None => {}
            }
            State::Repo(Box::new(panel))
        } else {
            State::NoRepo(InitPanel {
                dir: dir.clone(),
                button: Rect::default(),
                asked: false,
            })
        };
        let mut tool = Self {
            state,
            watch: RepoWatch::new(),
            jobs: Vec::new(),
            opener: Box::new(core_link::open),
            wanted,
            focus_files: true,
            width: 0,
            core: core_link::CoreLink::from_env(),
            zoomed: false,
            right_clicks: false,
            settings: GitSettings::from_env(),
            remote: None,
            shown_seconds: 0,
            autofetch: None,
            fetched_at: Instant::now(),
            queued: None,
            trusted: std::collections::HashSet::new(),
        };
        tool.follow_settings();
        // The pane's right-click menu is the files' one while a repository
        // is shown.
        if let (State::Repo(_), Some(core)) = (&tool.state, &tool.core) {
            tool.right_clicks = core.right_clicks_to_pane(true).is_ok();
        }
        let start = Instant::now();
        while let State::Repo(panel) = &mut tool.state {
            // What the first ticks report (a redraw, the fetch the panel
            // asks for and Liska does not make) needs no answer.
            let _ = panel.tick();
            if tool.start_steps() || start.elapsed() >= FIRST_STATUS_WAIT {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(tool)
    }

    /// What follows the first status: the submodule the pane was started
    /// in is selected once the panel lists it, and the focus moves from the
    /// repository selector, where the panel starts, into the files.
    /// Answers whether all of it is done.
    fn start_steps(&mut self) -> bool {
        let State::Repo(panel) = &mut self.state else {
            return true;
        };
        if let Some((path, until)) = self.wanted.take() {
            if !panel.show_repo(&path) && Instant::now() < until {
                self.wanted = Some((path, until));
                return false;
            }
        }
        if self.focus_files {
            if panel
                .title()
                .contains(termide_i18n::t().git_status_loading())
            {
                return false;
            }
            self.focus_files = false;
            // Down from the selectors enters the file list, or the buttons
            // when nothing has changed.
            let down = crossterm::event::KeyEvent::from(KeyCode::Down);
            let normalizer = KeyNormalizer::new(KeyboardCaps::default());
            panel.handle_key(KeyChord::new(down, &normalizer));
        }
        true
    }

    /// Apply `[git]` of Liska's settings when it is new or changed.
    fn follow_settings(&mut self) -> bool {
        let Some((mode, autofetch)) = self.settings.changed() else {
            return false;
        };
        self.autofetch = autofetch;
        match &mut self.state {
            State::Repo(panel) => {
                panel.set_untracked_mode(mode);
                true
            }
            State::Message(_) | State::NoRepo(_) => false,
        }
    }

    /// Follow the settings file `path` instead of `LISKA_CONFIG_PATH`'s
    /// (tests).
    #[cfg(test)]
    pub(crate) fn follow_settings_at(&mut self, path: PathBuf) {
        self.settings = GitSettings {
            path: Some(path),
            seen: None,
        };
        self.follow_settings();
    }

    /// Replace how "open" requests are carried out (tests record them).
    pub fn set_opener(&mut self, opener: impl FnMut(&OpenRequest) -> io::Result<Opened> + 'static) {
        self.opener = Box::new(opener);
    }

    /// Whether a repository is shown, rather than a message.
    pub fn has_repo(&self) -> bool {
        matches!(self.state, State::Repo(_))
    }

    /// Whether a commit or discard started from a dialog still runs.
    pub fn is_busy(&self) -> bool {
        !self.jobs.is_empty() || self.remote.is_some()
    }

    fn status_panel(&self) -> Option<&GitStatusPanel> {
        match &self.state {
            State::Repo(panel) => Some(panel),
            State::Message(_) | State::NoRepo(_) => None,
        }
    }

    /// The selected row's file: its full path and whether it is staged.
    fn selected(&self) -> Option<(PathBuf, bool)> {
        let panel = self.status_panel()?;
        let (file, staged) = panel.selected_file()?;
        Some((panel.get_working_directory()?.join(file), staged))
    }

    fn ask_open(&mut self, request: OpenRequest, host: &mut HostCtx) {
        match (self.opener)(&request) {
            Ok(Opened::InCore) => {}
            // Outside Liska: this pane becomes the viewer (CORE_CONTRACT.md).
            Ok(Opened::ReplacePending) => host.quit(),
            Err(e) => host.error(format!(
                "Could not ask Liska to open {}: {e}",
                request.path.display()
            )),
        }
    }

    fn open_diff(&mut self, path: PathBuf, staged: bool, host: &mut HostCtx) {
        self.ask_open(OpenRequest::new(path, OpenKind::Diff { staged }), host);
    }

    fn open_editor(&mut self, path: PathBuf, host: &mut HostCtx) {
        if path.is_file() {
            self.ask_open(OpenRequest::new(path, OpenKind::Edit), host);
        } else {
            host.status(format!("{} is not there to edit", path.display()));
        }
    }

    /// The panel asked for the selected file: its diff, staged or not as the
    /// row is, or the file itself when the "edit" key asked.
    fn open_selected(&mut self, path: PathBuf, edit: bool, host: &mut HostCtx) {
        if edit {
            self.open_editor(path, host);
        } else {
            let staged = self.selected().is_some_and(|(_, staged)| staged);
            self.open_diff(path, staged, host);
        }
    }

    fn not_available(what: &str, instead: &str, host: &mut HostCtx) {
        let lines = vec![
            (String::new(), format!("{what} is {NOT_AVAILABLE}.")),
            (String::new(), instead.to_string()),
        ];
        let modal = InfoModal::new("Not available", lines);
        host.open_modal(Box::new(()), ActiveModal::Info(Box::new(modal)));
    }

    /// Run `work` on a worker; [`Tool::on_tick`] reports how it ended.
    fn spawn_job(&mut self, work: impl FnOnce() -> Result<String, String> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.jobs.push(Job {
            rx,
            committed: None,
            then: None,
        });
    }

    /// Commit as planned: stage first when the user agreed to, then commit
    /// or amend. The message box empties once it is done.
    fn commit_plan(&mut self, plan: CommitPlan) {
        let committed = plan.message.clone();
        let then = plan.then.clone().map(|op| (plan.repo.clone(), op));
        self.spawn_job(move || {
            let t = termide_i18n::t();
            if !plan.stage.is_empty() {
                git::stage_files(&plan.repo, &plan.stage)
                    .map_err(|e| t.git_commit_failed_fmt(&e))?;
            }
            let hash = if plan.amend {
                ops::amend(&plan.repo, plan.message.as_deref())
            } else {
                git::commit(&plan.repo, plan.message.as_deref().unwrap_or_default())
            };
            hash.map(|hash| t.git_committed_fmt(&hash))
                .map_err(|e| t.git_commit_failed_fmt(&e))
        });
        if let Some(job) = self.jobs.last_mut() {
            job.committed = committed;
            job.then = then;
        }
    }

    /// Run the commit the panel has ready, if any; and lend the pane the
    /// whole tab while the message is written in a narrow one.
    fn after_input(&mut self) {
        let State::Repo(panel) = &mut self.state else {
            return;
        };
        let commit = panel.take_commit();
        let remote = panel.take_remote();
        if let Some(plan) = commit {
            self.commit_plan(plan);
        }
        if let Some((dir, op)) = remote {
            self.start_remote(dir, op, false);
        }
        let writing = matches!(&self.state, State::Repo(panel) if panel.writing_message());
        let Some(core) = &self.core else {
            return;
        };
        if writing && !self.zoomed && self.width > 0 && self.width < COMMIT_WIDTH {
            self.zoomed = core.zoom(true).is_ok();
        } else if !writing && self.zoomed {
            self.zoomed = false;
            let _ = core.zoom(false);
        }
    }

    fn commit(&mut self, repo: PathBuf, message: String) {
        self.spawn_job(move || {
            let t = termide_i18n::t();
            git::commit(&repo, &message)
                .map(|hash| t.git_committed_fmt(&hash))
                .map_err(|e| t.git_commit_failed_fmt(&e))
        });
    }

    /// Carry out a discard the user agreed to: changes to files git knows,
    /// and the new files too when `delete_new`.
    fn discard(&mut self, plan: DiscardPlan, delete_new: bool) {
        self.spawn_job(move || {
            let mut done = Vec::new();
            if plan.tracked() > 0 {
                if plan.all {
                    ops::discard_all_tracked(&plan.repo)?;
                } else {
                    ops::discard_tracked(&plan.repo, &plan.staged, &plan.unstaged)?;
                }
                done.push(match plan.tracked() {
                    1 => "Discarded the changes to 1 file".to_string(),
                    n => format!("Discarded the changes to {n} files"),
                });
            }
            if delete_new && plan.untracked_files > 0 {
                ops::delete_untracked(&plan.repo, &plan.untracked)?;
                done.push(match plan.untracked_files {
                    1 => "deleted 1 new file".to_string(),
                    n => format!("deleted {n} new files"),
                });
            }
            let mut text = done.join(", ");
            if let Some(first) = text.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            Ok(text)
        });
    }

    /// The answer to the file properties box (Space on a file).
    fn file_action(
        &mut self,
        action: &str,
        file: PathBuf,
        repo: PathBuf,
        staged: bool,
        host: &mut HostCtx,
    ) {
        match action {
            "edit" => self.open_editor(repo.join(file), host),
            "diff" => self.open_diff(repo.join(file), staged, host),
            // The box is about the cursor's file: the same questions as the
            // discard key's.
            "revert" => {
                if let State::Repo(panel) = &mut self.state {
                    panel.clear_marks();
                    panel.ask_discard();
                }
            }
            _ => {}
        }
    }

    /// Start `op` in `dir`, unless one runs already. `auto`: started by
    /// the clock, quiet unless it is a sign-in or settings problem the user
    /// asked about before.
    fn start_remote(&mut self, dir: PathBuf, op: RemoteOp, auto: bool) {
        match &self.remote {
            // The user's own action does not wait for a fetch the clock
            // started: that one is cancelled, and this runs when it ends.
            Some(running) if running.auto && !auto => {
                running.run.cancel();
                self.queued = Some((dir, op));
                return;
            }
            Some(_) => return,
            None => {}
        }
        let trust = self.trusted.contains(&dir);
        let run = RemoteRun::start(dir.clone(), op, trust);
        // A fetch by the clock is quiet: the pane does not show it.
        if let (State::Repo(panel), false) = (&mut self.state, auto) {
            panel.set_remote_busy(Some(run.op.doing()));
        }
        self.shown_seconds = 0;
        if matches!(run.op, RemoteOp::Fetch | RemoteOp::Pull | RemoteOp::Sync) {
            self.fetched_at = Instant::now();
        }
        self.remote = Some(Running { dir, run, auto });
    }

    /// Report the operation with a remote when it ends; meanwhile redraw
    /// the bar once a second for its clock. Answers whether to redraw.
    fn poll_remote(&mut self, host: &mut HostCtx) -> bool {
        let Some(running) = &self.remote else {
            return false;
        };
        let Some(outcome) = running.run.poll() else {
            let seconds = running.run.started.elapsed().as_secs();
            return std::mem::replace(&mut self.shown_seconds, seconds) != seconds;
        };
        let Some(Running { dir, run, auto }) = self.remote.take() else {
            return false;
        };
        if let State::Repo(panel) = &mut self.state {
            panel.set_remote_busy(None);
        }
        match outcome {
            Outcome::Done(notice) if !auto => host.status(notice),
            Outcome::Cancelled if !auto => host.status(format!("{} cancelled", run.op.name())),
            Outcome::Failed(failure) if !auto => self.show_failure(dir, run.op, failure, host),
            _ => {}
        }
        if let Some((dir, op)) = self.queued.take() {
            self.start_remote(dir, op, false);
        }
        // The branch, its counts and maybe the files have moved.
        self.panel().handle_command(PanelCommand::Reload);
        true
    }

    /// The box that says an operation with a remote failed, in git's words,
    /// with what can be done next.
    fn show_failure(&mut self, dir: PathBuf, op: RemoteOp, failure: Failure, host: &mut HostCtx) {
        let mut lines: Vec<(String, String)> = failure
            .text
            .lines()
            .map(|line| (String::new(), line.to_string()))
            .collect();
        let mut buttons = Vec::new();
        let mut retry = None;
        let hint = if failure.conflicts {
            let label = match remote::stopped(&dir) {
                Some(remote::Stopped::Rebase) => "Abort rebase",
                _ => "Abort merge",
            };
            buttons.push(ActionButton::new(label, "abort"));
            Some("The conflicts are in Merge Changes: fix and stage them, then commit. Or abort.")
        } else if !failure.settings.is_empty() {
            // The repository's own settings name a program: the user sees
            // each one and says whether git may use it.
            for setting in &failure.settings {
                lines.push((String::new(), format!("  {setting}")));
            }
            buttons.push(ActionButton::new("Use it", "use"));
            buttons.push(ActionButton::new("Run in a shell pane", "shell"));
            buttons.push(ActionButton::new("Cancel", "cancel"));
            retry = Some(op);
            Some("Use it if you set it yourself. Liska asks once for each repository.")
        } else if failure.sign_in {
            buttons.push(ActionButton::new("Run in a shell pane", "shell"));
            Some("Git needs to ask you something, or was not let in. A shell pane lets it ask.")
        } else {
            None
        };
        if let Some(hint) = hint {
            lines.push((String::new(), String::new()));
            lines.push((String::new(), hint.to_string()));
        }
        if retry.is_none() {
            buttons.push(ActionButton::new("OK", "ok"));
        }
        let modal = InfoActionModal::new(failure.title, lines, buttons);
        let token = FailureToken {
            dir,
            command: failure.command,
            retry,
        };
        host.open_modal(Box::new(token), ActiveModal::InfoAction(Box::new(modal)));
    }

    /// Open a shell pane below in `dir` and run `command` there, where git
    /// can ask what it could not ask the pane.
    fn run_in_shell(&mut self, dir: &Path, command: &str, host: &mut HostCtx) {
        match &self.core {
            Some(core) => {
                if let Err(e) = core.run_in_shell(dir, command) {
                    host.error(format!("Could not open a shell pane: {e}"));
                }
            }
            None => host.status(format!("Run {command} in a shell, in {}", dir.display())),
        }
    }

    /// Make the folder a repository, and show it.
    fn init_here(&mut self, host: &mut HostCtx) {
        let State::NoRepo(panel) = &mut self.state else {
            return;
        };
        panel.asked = false;
        let dir = panel.dir.clone();
        if let Err(e) = remote::init(&dir) {
            host.error(e);
            return;
        }
        let root = git::find_repo_root(&dir).unwrap_or(dir);
        let mut panel = GitStatusPanel::new_for_repo(root.clone(), None);
        panel.offer_only_local_actions();
        self.state = State::Repo(Box::new(panel));
        self.focus_files = true;
        if let Some(core) = &self.core {
            self.right_clicks = core.right_clicks_to_pane(true).is_ok();
        }
        host.status(format!("Initialized a repository in {}", root.display()));
    }

    /// Fetch by itself, every `[git] autofetch` minutes.
    fn autofetch_due(&mut self) {
        let Some(every) = self.autofetch else {
            return;
        };
        if self.remote.is_some() || self.fetched_at.elapsed() < every {
            return;
        }
        let dir = match &self.state {
            State::Repo(panel) if !panel.remotes().is_empty() => panel.shown_dir(),
            _ => None,
        };
        match dir {
            Some(dir) => self.start_remote(dir, RemoteOp::Fetch, true),
            None => self.fetched_at = Instant::now(),
        }
    }

    /// What the bar says while an operation with a remote runs.
    fn remote_text(&self) -> Option<String> {
        let running = self.remote.as_ref()?;
        if running.run.cancelling() {
            return Some("Cancelling…".into());
        }
        let seconds = running.run.started.elapsed().as_secs();
        Some(format!(
            "{}… {seconds} s · esc cancels",
            running.run.op.doing()
        ))
    }

    /// Report the jobs that ended. Answers whether any did.
    fn poll_jobs(&mut self, host: &mut HostCtx) -> bool {
        let mut ended = Vec::new();
        self.jobs.retain_mut(|job| match job.rx.try_recv() {
            Ok(result) => {
                ended.push((result, job.committed.take(), job.then.take()));
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                ended.push((
                    Err("the git command stopped unexpectedly".to_string()),
                    None,
                    None,
                ));
                false
            }
        });
        if ended.is_empty() {
            return false;
        }
        for (result, committed, then) in ended {
            match result {
                Ok(notice) => {
                    host.status(notice);
                    if let (Some(message), State::Repo(panel)) = (committed, &mut self.state) {
                        panel.committed(&message);
                    }
                    // Commit & Push, Commit & Sync.
                    // Asked as its key would: a branch with no upstream is
                    // published.
                    if let (Some((_, op)), State::Repo(panel)) = (then, &mut self.state) {
                        panel.request_remote(op);
                    }
                }
                Err(error) => host.error(error),
            }
        }
        // Whether it worked or not, the index or the tree may have moved.
        self.panel().handle_command(PanelCommand::Reload);
        true
    }
}

impl Tool for GitTool {
    fn panel(&mut self) -> &mut dyn Panel {
        match &mut self.state {
            State::Repo(panel) => panel.as_mut(),
            State::Message(panel) => panel,
            State::NoRepo(panel) => panel,
        }
    }

    fn panel_ref(&self) -> &dyn Panel {
        match &self.state {
            State::Repo(panel) => panel.as_ref(),
            State::Message(panel) => panel,
            State::NoRepo(panel) => panel,
        }
    }

    /// The bar: what acts on the selection, or on the cursor's row, and
    /// the menu with the rest. Each action shows its key.
    fn bar(&self) -> Option<Bar> {
        let panel = self.status_panel()?;
        let help = self.remote_text().or_else(|| Some("? help".to_string()));
        if panel.shows_unchecked_branch() {
            return Some(Bar {
                items: vec![
                    BarItem::new("o", "Checkout", true, "checkout"),
                    BarItem::new("m", "More", false, "more"),
                ],
                right: help,
            });
        }
        if panel.writing_message() {
            let empty = panel.message_text().trim().is_empty();
            return Some(Bar {
                items: vec![
                    BarItem::new("ctrl+enter", "Commit", true, "commit"),
                    BarItem::new("esc", "Done", false, "leave"),
                ],
                right: empty.then(|| "↑ last message".to_string()),
            });
        }
        let c = panel.action_counts();
        if c.marked == 0 {
            return Some(Bar {
                items: vec![
                    BarItem::new("s", "Stage", true, "stage"),
                    BarItem::new("u", "Unstage", false, "unstage"),
                    BarItem::new("d", "Discard", false, "discard"),
                    BarItem::new("c", "Commit", true, "commit"),
                    BarItem::new("m", "More", false, "more"),
                ]
                .into_iter()
                .chain(
                    (!panel.remotes().is_empty())
                        .then(|| BarItem::new("p", "Remote", false, "remote")),
                )
                .collect(),
                right: help,
            });
        }
        let mut items = Vec::new();
        for (count, key, word, main, id) in [
            (c.stage, "s", "Stage", true, "stage"),
            (c.unstage, "u", "Unstage", false, "unstage"),
            (c.discard, "d", "Discard", false, "discard"),
            (c.ignore, "i", "Ignore", false, "ignore"),
        ] {
            if count > 0 {
                items.push(BarItem::new(key, format!("{word} {count}"), main, id));
            }
        }
        items.push(BarItem::new("esc", "Clear", false, "clear"));
        Some(Bar {
            items,
            right: self
                .remote_text()
                .or_else(|| Some(format!("{} selected", c.marked))),
        })
    }

    fn press(&mut self, id: &'static str, _host: &mut HostCtx) -> Vec<PanelEvent> {
        let action = match id {
            "stage" => PaneAction::Stage,
            "unstage" => PaneAction::Unstage,
            "discard" => PaneAction::Discard,
            "ignore" => PaneAction::Ignore,
            "clear" => PaneAction::ClearSelection,
            "commit" => PaneAction::Commit,
            "more" => PaneAction::More,
            "remote" => PaneAction::Remote,
            "checkout" => PaneAction::Checkout,
            "leave" => PaneAction::LeaveMessage,
            _ => return Vec::new(),
        };
        self.focus_files = false;
        let events = match &mut self.state {
            State::Repo(panel) => panel.press(action),
            State::Message(_) | State::NoRepo(_) => Vec::new(),
        };
        self.after_input();
        events
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        if !self.has_repo() {
            return &[];
        }
        &[
            (
                "space, insert",
                "select the file or folder, for several at once",
            ),
            ("shift+↑↓", "select while moving"),
            ("ctrl+a / esc", "select every file / none"),
            ("ctrl+click", "select a file with the mouse"),
            ("s", "stage the selected files, or the row's"),
            ("u", "unstage them"),
            ("d, backspace", "discard them, after asking"),
            ("i", "add new files to .gitignore"),
            ("p", "the remote: then s sync, d pull, u push, f fetch"),
            ("f", "fetch"),
            ("b", "switch branch; type a new name to create one"),
            ("enter", "show what changed"),
            ("e", "edit the file, or each selected one"),
            ("t", "a flat list, or the tree"),
            ("F12", "file details"),
            ("tab", "to the buttons: stage all, commit"),
            ("ctrl+r", "read the status again"),
            ("q", "quit"),
        ]
    }

    fn quit_keys(&self) -> QuitKeys {
        // An open repository or branch list has a filter that takes typing.
        let typing = self.panel_ref().captures_escape();
        QuitKeys {
            q: !typing,
            ctrl_c: !typing,
            ctrl_q: true,
        }
    }

    fn handle_key(&mut self, chord: KeyChord, host: &mut HostCtx) -> Vec<PanelEvent> {
        let key = chord.raw;
        // The user has taken the focus where they want it.
        self.focus_files = false;
        let typing = self.panel_ref().captures_escape();
        // `esc` cancels what runs with the remote, unless it has something
        // nearer to close: a menu, the message box, the selection.
        if key.code == KeyCode::Esc && !typing {
            if let Some(running) = &self.remote {
                running.run.cancel();
                return Vec::new();
            }
        }
        // `i` makes a folder in no repository one.
        if matches!(self.state, State::NoRepo(_))
            && key.modifiers.is_empty()
            && key.code == KeyCode::Char('i')
        {
            self.init_here(host);
            return Vec::new();
        }
        // `e`: the selected file in the editor. The panel's own key for it
        // is F4, which a terminal or the multiplexer may keep for itself.
        if !typing && key.modifiers.is_empty() && key.code == KeyCode::Char('e') {
            // The marked files, each in an editor, or the cursor's file.
            let marked = self
                .status_panel()
                .filter(|panel| panel.has_marks())
                .map(GitStatusPanel::target_files);
            let paths =
                marked.unwrap_or_else(|| self.selected().map(|(p, _)| p).into_iter().collect());
            for path in paths {
                self.open_editor(path, host);
            }
            return Vec::new();
        }
        let edit = key.code == KeyCode::F(4);
        let mut rest = Vec::new();
        for event in self.panel().handle_key(chord) {
            match event {
                PanelEvent::OpenFile(path) => self.open_selected(path, edit, host),
                other => rest.push(other),
            }
        }
        self.after_input();
        rest
    }

    fn on_event(&mut self, event: PanelEvent, host: &mut HostCtx) {
        match event {
            // A double click on a file.
            PanelEvent::OpenFile(path) => self.open_selected(path, false, host),
            // "Open file" from a menu or a row's button: the editor.
            PanelEvent::OpenFileAt { path, .. } => self.open_editor(path, host),
            PanelEvent::OpenGitDiff {
                repo_path,
                commit_hash: None,
                file_path: Some(file),
            } => {
                let staged = self.selected().is_some_and(|(_, staged)| staged);
                self.open_diff(repo_path.join(file), staged, host);
            }
            PanelEvent::OpenGitDiff { .. } => Self::not_available(
                "The diff of all files",
                "Press Enter on a file to see its diff.",
                host,
            ),
            // The panel asks to fetch when it opens and on its refresh key.
            // Liska fetches when asked (`f`), or every `[git] autofetch`
            // minutes: the counts are those of the last fetch.
            PanelEvent::GitOperation {
                operation: GitOperationType::Fetch,
                ..
            }
            | PanelEvent::CancelGitOperation => {}
            PanelEvent::GitOperation { operation, .. } => {
                let action = match operation {
                    GitOperationType::Push => PaneAction::Push,
                    _ => PaneAction::Pull,
                };
                if let State::Repo(panel) = &mut self.state {
                    panel.press(action);
                }
                self.after_input();
            }
            PanelEvent::OpenGitLog { .. } => {
                Self::not_available("The commit log", "Run `git log` in a shell pane.", host);
            }
            PanelEvent::OpenStashDropdown { .. } => {
                Self::not_available(
                    "The stash list",
                    "Pop stash and Apply stash are in More.",
                    host,
                );
            }
            _ => {}
        }
    }

    fn render_overlay(&mut self, area: Rect, _buf: &mut Buffer, _theme: &termide_theme::Theme) {
        self.width = area.width;
    }

    fn take_modal(&mut self) -> Option<(Box<dyn Any>, ActiveModal)> {
        let State::Repo(panel) = &mut self.state else {
            return None;
        };
        let (request, modal) = panel.take_modal_request()?;
        Some((Box::new(request), modal))
    }

    fn on_modal_result(
        &mut self,
        token: Box<dyn Any>,
        result: ModalResult<ModalOutput>,
        host: &mut HostCtx,
    ) {
        // The box of a failed push or pull: a shell pane, or abort the merge.
        let token = match token.downcast::<FailureToken>() {
            Ok(failure) => {
                if let ModalResult::Confirmed(value) = result {
                    match value.get::<InfoActionResult>() {
                        Some(InfoActionResult::Action(a)) if a == "shell" => {
                            self.run_in_shell(&failure.dir, &failure.command, host);
                        }
                        Some(InfoActionResult::Action(a)) if a == "use" => {
                            if let Some(op) = failure.retry.clone() {
                                self.trusted.insert(failure.dir.clone());
                                self.start_remote(failure.dir.clone(), op, false);
                            }
                        }
                        Some(InfoActionResult::Action(a)) if a == "abort" => {
                            if let State::Repo(panel) = &mut self.state {
                                panel.abort_merge();
                            }
                        }
                        _ => {}
                    }
                }
                return;
            }
            Err(token) => token,
        };
        // Anything but the panel's request is one of this tool's own notices.
        let Ok(request) = token.downcast::<PaneRequest>() else {
            return;
        };
        // A cancelled dialog leaves everything as it was.
        let ModalResult::Confirmed(value) = result else {
            return;
        };
        let confirmed = value.get::<bool>().copied().unwrap_or(false);
        let action = match *request {
            PaneRequest::Pending(action) => *action,
            PaneRequest::Notice => return,
            PaneRequest::Commit(plan) => {
                if confirmed {
                    self.commit_plan(*plan);
                }
                return;
            }
            PaneRequest::Publish(remotes) => {
                let picked = value.get::<usize>().and_then(|&i| remotes.get(i)).cloned();
                if let (Some(remote), State::Repo(panel)) = (picked, &mut self.state) {
                    panel.publish_to(remote);
                }
                self.after_input();
                return;
            }
            PaneRequest::CreateBranch => {
                if let (Some(name), State::Repo(panel)) = (value.get::<String>(), &mut self.state) {
                    panel.create_branch(name.clone());
                }
                return;
            }
            PaneRequest::StashAndSwitch(plan) => {
                if let (true, State::Repo(panel)) = (confirmed, &mut self.state) {
                    panel.stash_and_switch(*plan);
                }
                return;
            }
            PaneRequest::Discard(plan) => {
                // A choice between the changes alone and the new files too, or
                // a plain yes to the one question asked.
                let choice = match value.get::<InfoActionResult>() {
                    Some(InfoActionResult::Action(choice)) => Some(choice.as_str()),
                    _ => None,
                };
                let plan = *plan;
                match choice {
                    Some(DISCARD_TRACKED) => self.discard(plan, false),
                    Some(DISCARD_ALL) => self.discard(plan, true),
                    Some(_) => {}
                    None if confirmed => {
                        let only_new = plan.tracked() == 0;
                        self.discard(plan, only_new);
                    }
                    None => {}
                }
                return;
            }
        };
        match action {
            PendingAction::GitCommit { repo_path } => {
                if let Some(message) = value.get::<String>() {
                    self.commit(repo_path, message.clone());
                }
            }
            PendingAction::GitFileAction {
                file_path,
                repo_path,
                is_staged,
            } => {
                if let Some(InfoActionResult::Action(action)) = value.get::<InfoActionResult>() {
                    let action = action.clone();
                    self.file_action(&action, file_path, repo_path, is_staged, host);
                }
            }
            _ => {}
        }
    }

    fn on_tick(&mut self, host: &mut HostCtx) -> bool {
        if (self.focus_files || self.wanted.is_some()) && self.start_steps() {
            host.redraw();
        }
        if self.follow_settings() {
            host.redraw();
        }
        // A click on the box or its button reaches the panel without a key.
        self.after_input();
        if matches!(&self.state, State::NoRepo(panel) if panel.asked) {
            self.init_here(host);
            host.redraw();
        }
        self.autofetch_due();
        let remote_ended = self.poll_remote(host);
        let State::Repo(panel) = &mut self.state else {
            return remote_ended;
        };
        // The working copy shown changes with the repository and branch
        // lists; the watch follows it.
        if let CommandResult::FsWatchInfo {
            current_path,
            is_git_repo,
            ..
        } = panel.handle_command(PanelCommand::GetFsWatchInfo)
        {
            self.watch.set_root(is_git_repo.then_some(current_path));
        }
        if self.watch.poll() {
            // Refreshes on a worker, without the loading mark in the title;
            // the panel asks for a redraw when the new lists land.
            panel.handle_command(PanelCommand::MarkStale);
        }
        self.poll_jobs(host) | remote_ended
    }
}

#[cfg(test)]
pub(crate) mod tests;
