//! `liska-tools files [path]`: the file manager.
//!
//! termide's `FileManager` panel browses, selects and previews by itself, but
//! only *requests* everything that changes the disk: it hands out a
//! `(PendingAction, ActiveModal)` pair and expects the application to act on
//! the answer. This module is that application for one panel: what termide's
//! `app/modal_handler.rs`, `app/modal/*` and `app/operation_manager_handler.rs`
//! do for the file manager, cut down to local folders.
//!
//! - The `PendingAction` travels as the dialog token; [`FilesTool::answer`]
//!   routes every variant the panel can raise. Those outside Liska's scope
//!   (remote locations, pack and unpack, the directory switcher) answer
//!   "not available in Liska".
//! - Copy, move, delete and trash run on termide's `file-ops` workers, so the
//!   interface never waits on the disk. A running operation shows a progress
//!   box after a moment; Esc asks whether to cancel it. A name that is taken
//!   raises termide's conflict dialog (skip, overwrite, rename, and the same
//!   for all).
//! - With one panel there is no "other panel": copy and move ask for the
//!   destination, pre-filled with the current directory.
//! - Opening a file asks the Liska core ([`crate::core_link`]); nothing is
//!   ever run from the folder being browsed, and there is no "open with the
//!   system application".

mod watch;

use std::any::Any;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use termide_config::Config;
use termide_core::{HotkeyTable, KeyChord, Panel, PanelEvent};
use termide_file_ops::{
    ConflictResolution as WorkerAnswer, OperationEvent, OperationId, OperationManager,
    OperationPath, OperationPhase, OperationProgress, OperationRequest, OperationResult,
};
use termide_modal::{
    ActionButton, ActiveModal, ConfirmModal, ConflictModal, ConflictResolution, InfoActionModal,
    InfoActionResult, InputModal, ModalOutput, ModalResult,
};
use termide_panel_file_manager::{FileGitInfo, FileManager, GIT_INFO_PLACEHOLDER};
use termide_state::{PendingAction, WorkerConflict};
use termide_theme::Theme;
use termide_ui::path_utils;
use termide_vfs::VfsManager;

use crate::core_link::{self, CoreLink, OpenKind, OpenRequest, Opened};
use crate::host::progress::{self, Progress};
use crate::host::{HostCtx, QuitKeys, Tool};

/// The answer to everything Liska leaves out.
pub const NOT_AVAILABLE: &str = "not available in Liska";

/// An operation shorter than this never shows its progress box.
const PROGRESS_AFTER: Duration = Duration::from_millis(400);

/// How long [`FilesTool::open`] waits for the first listing, so the first
/// frame drawn is the complete one.
const FIRST_LISTING: Duration = Duration::from_millis(250);

/// How long after its start [`FilesTool::open`] still waits for the git
/// status marks before drawing without them.
const FIRST_MARKS: Duration = Duration::from_millis(90);

/// Which key asked for a file to be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// Enter, the edit key or a double click: the user's editor rule.
    Open,
    /// The view key: a rendered, read-only preview.
    Preview,
    /// The "open with the system application" key.
    External,
}

/// What an operation is called in the progress box and the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verb {
    Copy,
    Move,
    Rename,
    Delete,
    Trash,
}

impl Verb {
    fn title(self) -> &'static str {
        match self {
            Verb::Copy => "Copy",
            Verb::Move => "Move",
            Verb::Rename => "Rename",
            Verb::Delete => "Delete",
            Verb::Trash => "Move to trash",
        }
    }

    fn done(self) -> &'static str {
        match self {
            Verb::Copy => "Copied",
            Verb::Move => "Moved",
            Verb::Rename => "Renamed",
            Verb::Delete => "Deleted",
            Verb::Trash => "Moved to trash",
        }
    }
}

/// The operation in flight. One at a time.
struct Running {
    id: OperationId,
    verb: Verb,
    /// One name, or "N items".
    what: String,
    started: Instant,
    progress: Option<OperationProgress>,
    ticks: usize,
}

pub struct FilesTool {
    panel: FileManager,
    /// The keys whose file-open events need telling apart.
    keys: HotkeyTable,
    /// The core's CLI when inside Liska; read once at start.
    core: Option<CoreLink>,
    /// Dialogs of the tool's own, shown before the panel's next request.
    queued: VecDeque<(PendingAction, ActiveModal)>,
    ops: Option<OperationManager>,
    running: Option<Running>,
    watch: watch::Watch,
    /// Results the file-info dialog is still waiting for.
    dir_size: Option<Receiver<termide_state::DirSizeResult>>,
    git_info: Option<Receiver<FileGitInfo>>,
    /// Whether the listing asked for last (at start, after an operation)
    /// has arrived.
    listed: bool,
    /// Every open request made, newest last (the tests read it).
    opened: Vec<OpenRequest>,
}

impl FilesTool {
    /// The file manager on `path`, or on the current directory.
    pub fn open(path: Option<&Path>) -> anyhow::Result<Self> {
        let start = match path {
            Some(path) => {
                let meta = std::fs::metadata(path)
                    .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                if meta.is_dir() {
                    path.to_path_buf()
                } else {
                    anyhow::bail!("{}: not a directory", path.display());
                }
            }
            None => std::env::current_dir()?,
        };
        let start = std::path::absolute(&start).unwrap_or(start);
        let mut panel = FileManager::new_with_path(start);
        // The listing is read on a worker thread; take it as soon as it lands
        // rather than a host tick later.
        let started = Instant::now();
        let mut listed = panel.check_async_reload();
        while !listed && started.elapsed() < FIRST_LISTING {
            std::thread::sleep(Duration::from_millis(1));
            listed = panel.check_async_reload();
        }
        // The git marks too, when git answers soon enough: otherwise they
        // would wait for the host's first tick.
        while panel.is_git_status_loading() && started.elapsed() < FIRST_MARKS {
            std::thread::sleep(Duration::from_millis(1));
            panel.check_git_status_async();
        }

        let mut config = Config::default();
        config.normalize();
        let bindings = &config.file_manager.keybindings;
        let mut keys = HotkeyTable::new();
        keys.insert("view", &bindings.view);
        keys.insert("open_external", &bindings.open_external);

        Ok(Self {
            panel,
            keys,
            core: CoreLink::from_env(),
            queued: VecDeque::new(),
            ops: None,
            running: None,
            watch: watch::Watch::default(),
            dir_size: None,
            git_info: None,
            listed,
            opened: Vec::new(),
        })
    }

    pub fn file_manager(&self) -> &FileManager {
        &self.panel
    }

    pub fn file_manager_mut(&mut self) -> &mut FileManager {
        &mut self.panel
    }

    /// Whether a copy, move or delete is still at work.
    pub fn is_busy(&self) -> bool {
        self.running.is_some()
    }

    /// Whether the listing asked for at start or after the last operation
    /// is on screen.
    pub fn is_listed(&self) -> bool {
        self.listed
    }

    /// The open requests made so far, oldest first.
    pub fn opened(&self) -> &[OpenRequest] {
        &self.opened
    }

    /// Use `core` instead of the environment (tests).
    pub fn set_core(&mut self, core: Option<CoreLink>) {
        self.core = core;
    }

    // ----------------------------------------------------------------
    // Opening files
    // ----------------------------------------------------------------

    fn open_path(
        &mut self,
        path: PathBuf,
        kind: OpenKind,
        line: Option<usize>,
        host: &mut HostCtx,
    ) {
        let request = OpenRequest { path, kind, line };
        self.opened.push(request.clone());
        match core_link::open_with(self.core.as_ref(), &request) {
            Ok(Opened::InCore) => {}
            // Outside Liska: this process becomes the editor or viewer.
            Ok(Opened::ReplacePending) => host.quit(),
            Err(e) => host.error(format!("Could not ask Liska to open the file: {e}")),
        }
    }

    /// A panel event that is this tool's to answer; `Err` gives back the
    /// ones that are the host's.
    fn file_event(
        &mut self,
        event: PanelEvent,
        asked: Asked,
        host: &mut HostCtx,
    ) -> Result<(), PanelEvent> {
        let by_key = |asked| match asked {
            Asked::Preview => OpenKind::Preview,
            _ => OpenKind::Edit,
        };
        match event {
            // Enter on a program would run it in termide. Here it opens like
            // any other file: nothing in the folder is ever executed.
            PanelEvent::OpenFile(path)
            | PanelEvent::EditBinary(path)
            | PanelEvent::ExecuteFile(path) => self.open_path(path, OpenKind::Edit, None, host),
            PanelEvent::OpenFileAt { path, line, .. } => {
                self.open_path(path, OpenKind::Edit, Some(line.max(1)), host)
            }
            PanelEvent::ViewFile(path)
            | PanelEvent::ViewMarkdown(path)
            | PanelEvent::ViewMermaid(path)
            | PanelEvent::ViewCsv(path)
            | PanelEvent::ViewHtml(path) => self.open_path(path, OpenKind::Preview, None, host),
            // Raised by Enter and by the view key alike.
            PanelEvent::PreviewMedia(path)
            | PanelEvent::ViewBinary(path)
            | PanelEvent::ViewDatabase(path) => self.open_path(path, by_key(asked), None, host),
            // termide hands images and video to the desktop's handler on
            // Enter. A handler is picked by what the file claims to be, and
            // some kinds (launchers, scripts, shortcuts) are run by it, so
            // Liska never calls one.
            PanelEvent::OpenExternal(path) => match asked {
                Asked::External => host.status(format!(
                    "Open with the system application is {NOT_AVAILABLE}"
                )),
                asked => self.open_path(path, by_key(asked), None, host),
            },
            PanelEvent::OpenRemoteFile(_)
            | PanelEvent::CredentialsRequired { .. }
            | PanelEvent::CredentialsAccepted { .. } => {
                host.error(format!("Remote locations are {NOT_AVAILABLE}"))
            }
            PanelEvent::OpenDirectorySwitcher => host.status(format!(
                "The directory switcher (bookmarks, connections) is {NOT_AVAILABLE}"
            )),
            PanelEvent::ShowConfirm { .. } => {
                // Only "replace in files" reaches here: the host answers the
                // panel's ordinary confirmations itself.
                host.error(format!("Replace in files is {NOT_AVAILABLE}"))
            }
            other => return Err(other),
        }
        Ok(())
    }

    // ----------------------------------------------------------------
    // Dialog requests
    // ----------------------------------------------------------------

    fn info(title: &str, message: impl Into<String>) -> (PendingAction, ActiveModal) {
        let modal = InfoActionModal::new(
            title,
            vec![(String::new(), message.into())],
            vec![ActionButton::new("OK", "ok")],
        );
        (
            PendingAction::VfsMessage,
            ActiveModal::InfoAction(Box::new(modal)),
        )
    }

    fn unavailable(what: &str) -> (PendingAction, ActiveModal) {
        Self::info("Not available", format!("{what} is {NOT_AVAILABLE}."))
    }

    fn summary(paths: &[PathBuf]) -> String {
        match paths {
            [one] => path_utils::get_file_name_str(one).to_string(),
            many => format!("{} items", many.len()),
        }
    }

    /// What to show for a request of the panel's: its own dialog, another
    /// in its place, or nothing.
    fn prepare(
        &mut self,
        action: PendingAction,
        modal: ActiveModal,
    ) -> Option<(PendingAction, ActiveModal)> {
        let changes_disk = matches!(
            action,
            PendingAction::CreateFile { .. }
                | PendingAction::CreateDirectory { .. }
                | PendingAction::DeletePath { .. }
                | PendingAction::TrashPath { .. }
                | PendingAction::CopyPath { .. }
                | PendingAction::MovePath { .. }
        );
        if changes_disk && self.running.is_some() {
            return Some(Self::info(
                "Busy",
                "Another file operation is still running. Wait for it, or press Esc to cancel it.",
            ));
        }
        let in_archive = self.panel.is_remote();
        match &action {
            // There is one panel: nothing to switch to.
            PendingAction::NextPanel | PendingAction::PrevPanel => None,
            PendingAction::CopyPath {
                sources,
                target_directory: None,
                ..
            }
            | PendingAction::MovePath {
                sources,
                target_directory: None,
            } => {
                if in_archive {
                    return Some(Self::unavailable("Copying out of an archive"));
                }
                // termide offers the other panel's directory. With a single
                // panel the destination is typed, starting from here.
                let is_copy = matches!(action, PendingAction::CopyPath { .. });
                let verb = if is_copy { "Copy" } else { "Move" };
                let mut here = self.panel.get_current_directory().display().to_string();
                if !here.ends_with(std::path::MAIN_SEPARATOR) {
                    here.push(std::path::MAIN_SEPARATOR);
                }
                let prompt = format!("{verb} {} to:", Self::summary(sources));
                let modal = InputModal::with_default(verb, prompt, here);
                Some((action, ActiveModal::Input(Box::new(modal))))
            }
            PendingAction::CopyPath { .. } if in_archive => {
                Some(Self::unavailable("Copying out of an archive"))
            }
            PendingAction::PackPaths { .. } => Some(Self::unavailable("Packing an archive")),
            PendingAction::UnpackArchives { .. } => Some(Self::unavailable("Unpacking an archive")),
            PendingAction::DeleteRemotePath { .. }
            | PendingAction::HostKey { .. }
            | PendingAction::ConnectionLost { .. } => Some(Self::unavailable("A remote location")),
            _ => {
                // The file-info dialog fills in a directory's size and the
                // git lines when their workers answer.
                if let Some(rx) = self.panel.dir_size_receiver.take() {
                    self.dir_size = Some(rx);
                }
                if let Some(rx) = self.panel.git_info_receiver.take() {
                    self.git_info = Some(rx);
                }
                Some((action, modal))
            }
        }
    }

    // ----------------------------------------------------------------
    // Answers
    // ----------------------------------------------------------------

    /// Act on the answer to a dialog: termide's `handle_modal_result` for the
    /// actions a file manager raises.
    fn answer(&mut self, action: PendingAction, value: ModalOutput, host: &mut HostCtx) {
        let yes = value.get::<bool>().copied().unwrap_or(false);
        let text = value.get::<String>().cloned();
        match action {
            PendingAction::CreateFile { .. } | PendingAction::CreateDirectory { .. } => {
                let Some(name) = text else { return };
                let is_dir = matches!(action, PendingAction::CreateDirectory { .. });
                let result = if is_dir {
                    self.panel.create_directory(name.clone())
                } else {
                    self.panel.create_file(name.clone())
                };
                match result {
                    Ok(_) => host.status(format!("Created {name}")),
                    Err(e) => host.error(format!("Could not create {name}: {e}")),
                }
            }
            PendingAction::DeletePath { paths } if yes => {
                let what = Self::summary(&paths);
                let sources = paths.into_iter().map(OperationPath::Local).collect();
                self.start(OperationRequest::delete(sources), Verb::Delete, what, host);
            }
            PendingAction::TrashPath { paths } if yes => {
                let what = Self::summary(&paths);
                let sources = paths.into_iter().map(OperationPath::Local).collect();
                self.start(OperationRequest::trash(sources), Verb::Trash, what, host);
            }
            PendingAction::DeletePath { .. } | PendingAction::TrashPath { .. } => {}
            PendingAction::CopyPath {
                sources,
                target_directory,
                create_symlink: false,
                ..
            } => self.transfer(false, sources, target_directory, yes, text, host),
            PendingAction::CopyPath { .. } => {
                host.error(format!("Creating links is {NOT_AVAILABLE}"))
            }
            PendingAction::MovePath {
                sources,
                target_directory,
            } => {
                if yes && termide_clipboard::is_cut(&sources) {
                    termide_clipboard::clear_cut();
                }
                self.transfer(true, sources, target_directory, yes, text, host)
            }
            PendingAction::SelectByMask { select } => {
                if let Some(mask) = text {
                    self.panel.apply_selection_mask(&mask, select);
                }
            }
            PendingAction::ArchivePassword { archive } => {
                if let Some(password) = text {
                    self.panel.open_archive_with_password(archive, password);
                }
            }
            PendingAction::GoToPath { current_directory } => {
                let Some(input) = text else { return };
                let input = input.trim();
                if input.is_empty() {
                    return;
                }
                if input.contains("://") {
                    host.error(format!("Remote locations are {NOT_AVAILABLE}: {input}"));
                    return;
                }
                let (path, _) =
                    path_utils::resolve_local_destination_input(&current_directory, input);
                if path.is_file() {
                    self.panel.navigate_to_file(&path);
                } else if path.is_dir() {
                    if let Err(e) = self.panel.navigate_to(path) {
                        host.error(e.to_string());
                    }
                } else {
                    host.error(format!("No such folder: {}", path.display()));
                }
            }
            PendingAction::FollowSymlink { target_path } => {
                if let Some(InfoActionResult::Action(name)) = value.get::<InfoActionResult>() {
                    if name == "follow" {
                        if target_path.is_dir() {
                            let _ = self.panel.navigate_to(target_path);
                        } else if target_path.is_file() {
                            self.open_path(target_path, OpenKind::Edit, None, host);
                        }
                    }
                }
            }
            PendingAction::GitFileAction {
                file_path,
                repo_path,
                ..
            } => {
                if let Some(InfoActionResult::Action(name)) = value.get::<InfoActionResult>() {
                    match name.as_str() {
                        "edit" => {
                            self.open_path(repo_path.join(file_path), OpenKind::Edit, None, host)
                        }
                        "close" | "ok" => {}
                        _ => host.error(format!("This git action is {NOT_AVAILABLE} here")),
                    }
                }
            }
            PendingAction::CancelOperation(id) if yes => {
                if let Some(ops) = self.ops.as_mut() {
                    ops.cancel(id);
                }
            }
            PendingAction::ResolveOperationConflict { conflict, renamed } => {
                let resolution = value
                    .get::<ConflictResolution>()
                    .copied()
                    .unwrap_or(ConflictResolution::Cancel);
                match worker_answer(resolution, renamed.as_deref()) {
                    Some(answer) => self.resolve(&conflict, answer),
                    None => self.ask_rename(conflict),
                }
            }
            PendingAction::RenameOperationConflict { conflict } => {
                let name = text.unwrap_or_default();
                match rename_target(&conflict.destination, &name) {
                    RenameTarget::Free => self.resolve(&conflict, WorkerAnswer::Rename(name)),
                    RenameTarget::Taken => self.ask_conflict(conflict, Some(name)),
                    RenameTarget::Invalid => self.ask_rename(conflict),
                }
            }
            // Dialogs that only inform, and permission changes, which are
            // applied while their dialog is open (`on_modal_poll`).
            PendingAction::VfsMessage
            | PendingAction::ClosePanel
            | PendingAction::ChangePermissions { .. }
            | PendingAction::CancelOperation(_)
            | PendingAction::NextPanel
            | PendingAction::PrevPanel => {}
            PendingAction::PackPaths { .. }
            | PendingAction::UnpackArchives { .. }
            | PendingAction::ConfirmUnpack { .. }
            | PendingAction::UnpackPassword { .. } => {
                host.error(format!("Packing and unpacking archives is {NOT_AVAILABLE}"))
            }
            PendingAction::DeleteRemotePath { .. }
            | PendingAction::CleanupPartialRemote { .. }
            | PendingAction::HostKey { .. }
            | PendingAction::ConnectionLost { .. }
            | PendingAction::Vault => host.error(format!("Remote locations are {NOT_AVAILABLE}")),
            // Nothing else is raised by a file manager.
            _ => host.error(format!("This action is {NOT_AVAILABLE}")),
        }
    }

    /// A dialog was dismissed without an answer.
    fn dismissed(&mut self, action: PendingAction) {
        match action {
            // The worker waits for some answer: none ends the operation.
            PendingAction::ResolveOperationConflict { conflict, .. } => {
                self.resolve(&conflict, WorkerAnswer::Cancel)
            }
            // Esc on the name goes back to the question.
            PendingAction::RenameOperationConflict { conflict } => {
                self.ask_conflict(conflict, None)
            }
            _ => {}
        }
    }

    // ----------------------------------------------------------------
    // Copy, move, rename
    // ----------------------------------------------------------------

    /// Start a copy or move. The answer is either a typed destination (the
    /// destination prompt, the rename prompt) or a plain yes (a paste, whose
    /// destination the panel already chose).
    fn transfer(
        &mut self,
        is_move: bool,
        sources: Vec<PathBuf>,
        target_directory: Option<PathBuf>,
        yes: bool,
        typed: Option<String>,
        host: &mut HostCtx,
    ) {
        if sources.is_empty() {
            return;
        }
        let here = self.panel.get_current_directory();
        let (destination, explicit_dir, typed_name) = match (typed, &target_directory) {
            (Some(text), base) => {
                let text = text.trim().to_string();
                if text.is_empty() {
                    return;
                }
                if text.contains("://") {
                    host.error(format!("Remote locations are {NOT_AVAILABLE}: {text}"));
                    return;
                }
                let base = base.as_ref().unwrap_or(&here);
                let (path, dir) = path_utils::resolve_local_destination_input(base, &text);
                (path, dir, true)
            }
            (None, Some(dir)) if yes => (dir.clone(), true, false),
            _ => return,
        };
        if sources.iter().any(|s| s.to_string_lossy().contains("://")) {
            host.error(format!("Remote locations are {NOT_AVAILABLE}"));
            return;
        }

        // A rename is a move of one entry to a new name beside it.
        let rename = is_move
            && typed_name
            && sources.len() == 1
            && target_directory.is_some()
            && destination.parent() == sources[0].parent();
        if rename && destination == sources[0] {
            return;
        }

        // Several entries, or a destination typed with a trailing separator,
        // go *into* the destination, which is made if it is not there. One
        // entry onto a name that is not a directory takes that name.
        let into_dir = explicit_dir || sources.len() > 1 || destination.is_dir();
        if into_dir && !destination.is_dir() {
            if let Err(e) = std::fs::create_dir_all(&destination) {
                host.error(format!("Could not create {}: {e}", destination.display()));
                return;
            }
        }
        // Refuse up front rather than fail part-way through.
        let single = sources.len() == 1;
        if let Some(source) = sources.iter().find(|source| {
            let lands =
                path_utils::resolve_batch_destination_path(source, &destination, single, into_dir);
            termide_file_ops::destination_overlap(source, &lands)
                == termide_file_ops::DestinationOverlap::InsideSource
        }) {
            host.error(format!(
                "Cannot put {} inside itself",
                path_utils::get_file_name_str(source)
            ));
            return;
        }

        let what = Self::summary(&sources);
        let sources = sources.into_iter().map(OperationPath::Local).collect();
        let destination = OperationPath::Local(destination);
        let (request, verb) = match (is_move, rename) {
            (true, true) => (OperationRequest::r#move(sources, destination), Verb::Rename),
            (true, false) => (OperationRequest::r#move(sources, destination), Verb::Move),
            (false, _) => (OperationRequest::copy(sources, destination), Verb::Copy),
        };
        self.start(request, verb, what, host);
    }

    fn start(&mut self, request: OperationRequest, verb: Verb, what: String, host: &mut HostCtx) {
        if self.running.is_some() {
            host.error("Another file operation is still running.");
            return;
        }
        let ops = self
            .ops
            .get_or_insert_with(|| OperationManager::new(Arc::new(VfsManager::new())));
        match ops.start_now(request) {
            Ok(id) => {
                self.running = Some(Running {
                    id,
                    verb,
                    what,
                    started: Instant::now(),
                    progress: None,
                    ticks: 0,
                });
                // Most operations are over before the next tick.
                self.poll_operations(host);
            }
            Err(e) => host.error(format!("{} failed: {e}", verb.title())),
        }
    }

    /// Take what the workers reported. `true` when the screen changed.
    fn poll_operations(&mut self, host: &mut HostCtx) -> bool {
        let Some(ops) = self.ops.as_mut() else {
            return false;
        };
        let events = ops.poll();
        let mut changed = false;
        for event in events {
            match event {
                OperationEvent::Progress(id, progress) => {
                    if let Some(running) = self.running.as_mut().filter(|r| r.id == id) {
                        running.progress = Some(progress);
                        changed = true;
                    }
                }
                OperationEvent::ConflictDetected(id, info) => {
                    let local = |path: &OperationPath| match path {
                        OperationPath::Local(path) => path.clone(),
                        OperationPath::Remote(path) => path.path.clone(),
                    };
                    self.ask_conflict(
                        WorkerConflict {
                            operation_id: id,
                            source: local(&info.source),
                            destination: local(&info.destination),
                            remaining_items: info.remaining_items,
                        },
                        None,
                    );
                    changed = true;
                }
                OperationEvent::Completed(id, result) => {
                    let Some(running) = self.running.take_if(|r| r.id == id) else {
                        continue;
                    };
                    changed = true;
                    self.finished(running, result, host);
                }
                OperationEvent::Started(_)
                | OperationEvent::Paused(_)
                | OperationEvent::Resumed(_) => {}
            }
        }
        changed
    }

    /// Report how an operation ended and show the folder as it is now.
    fn finished(&mut self, running: Running, result: OperationResult, host: &mut HostCtx) {
        let Running { verb, what, .. } = running;
        match result {
            OperationResult::Success | OperationResult::SuccessWithPath(_) => {
                host.status(format!("{} {what}", verb.done()))
            }
            OperationResult::PartialSuccess {
                completed,
                skipped,
                failed,
                failed_files,
            } => {
                if failed == 0 {
                    host.status(format!(
                        "{}: {completed} done, {skipped} skipped",
                        verb.title()
                    ));
                } else {
                    let mut message = format!(
                        "{}: {completed} done, {skipped} skipped, {failed} failed",
                        verb.title()
                    );
                    for line in failed_files.iter().take(5) {
                        message.push('\n');
                        message.push_str(line);
                    }
                    host.error(message);
                }
            }
            OperationResult::Failed(reason) => {
                host.error(format!("{} failed: {reason}", verb.title()))
            }
            OperationResult::Cancelled => host.status(format!("{} cancelled", verb.title())),
        }
        // Whatever happened, part of it may be on disk.
        self.panel.clear_selection();
        self.listed = self.panel.load_directory().is_err();
        host.redraw();
    }

    // ----------------------------------------------------------------
    // Conflicts
    // ----------------------------------------------------------------

    /// Ask about a name that is taken: the worker's destination, or the
    /// name just typed for the item when that one is taken too.
    fn ask_conflict(&mut self, conflict: WorkerConflict, renamed: Option<String>) {
        let shown = match &renamed {
            Some(name) => renamed_destination(&conflict.destination, name),
            None => conflict.destination.clone(),
        };
        let modal = ConflictModal::new(&conflict.source, &shown, conflict.remaining_items);
        self.queued.push_back((
            PendingAction::ResolveOperationConflict { conflict, renamed },
            ActiveModal::Conflict(Box::new(modal)),
        ));
    }

    fn ask_rename(&mut self, conflict: WorkerConflict) {
        let name = path_utils::get_file_name_str(&conflict.source).to_string();
        let modal = InputModal::with_default("Rename", "New name:", name);
        self.queued.push_back((
            PendingAction::RenameOperationConflict { conflict },
            ActiveModal::Input(Box::new(modal)),
        ));
    }

    fn resolve(&mut self, conflict: &WorkerConflict, answer: WorkerAnswer) {
        if let Some(ops) = self.ops.as_mut() {
            ops.resolve_conflict(conflict.operation_id, answer);
        }
    }

    // ----------------------------------------------------------------
    // Progress
    // ----------------------------------------------------------------

    fn progress(&self) -> Option<Progress> {
        let running = self.running.as_ref()?;
        if running.started.elapsed() < PROGRESS_AFTER {
            return None;
        }
        let mut shown = Progress {
            title: running.verb.title().to_string(),
            item: running.what.clone(),
            fraction: None,
            detail: String::new(),
            hint: "Esc cancel".to_string(),
            tick: running.ticks,
        };
        if let Some(progress) = &running.progress {
            if let Some(item) = progress.current_item.as_ref().filter(|i| !i.is_empty()) {
                shown.item.clone_from(item);
            }
            let phase = match progress.phase {
                OperationPhase::Scanning => "Scanning",
                OperationPhase::Cleaning => "Cleaning up",
                _ => "",
            };
            let mut detail = String::from(phase);
            if progress.total_files > 0 {
                if !detail.is_empty() {
                    detail.push_str(", ");
                }
                detail.push_str(&format!(
                    "{} / {} items",
                    progress.files_completed, progress.total_files
                ));
            }
            if progress.speed_bps > 0.0 {
                detail.push_str(&format!(
                    ", {}/s",
                    FileManager::format_size_static(progress.speed_bps as u64)
                ));
            }
            shown.detail = detail;
            if progress.phase != OperationPhase::Scanning
                && (progress.total_bytes > 0 || progress.total_files > 0)
            {
                shown.fraction = Some(progress.percentage());
            }
        }
        Some(shown)
    }

    /// Ask whether to cancel what is running.
    fn ask_cancel(&mut self) {
        let Some(running) = &self.running else { return };
        let already = self
            .queued
            .iter()
            .any(|(action, _)| matches!(action, PendingAction::CancelOperation(_)));
        if already {
            return;
        }
        let message = format!("{} {}: stop now?", running.verb.title(), running.what);
        let modal = ConfirmModal::new("Cancel operation", message).defaulting_to_no();
        self.queued.push_back((
            PendingAction::CancelOperation(running.id),
            ActiveModal::Confirm(Box::new(modal)),
        ));
    }
}

/// The worker's answer for a conflict dialog's; `None` for Rename, whose
/// name is asked for first. With `renamed`, the dialog was about a name the
/// user typed that is taken too: overwriting puts the item under it.
fn worker_answer(resolution: ConflictResolution, renamed: Option<&str>) -> Option<WorkerAnswer> {
    use ConflictResolution as Modal;
    Some(match (resolution, renamed) {
        (Modal::Overwrite | Modal::OverwriteAll, Some(name)) => {
            WorkerAnswer::Rename(name.to_string())
        }
        (Modal::Overwrite, None) => WorkerAnswer::Overwrite,
        (Modal::OverwriteAll, None) => WorkerAnswer::OverwriteAll,
        (Modal::Skip, _) => WorkerAnswer::Skip,
        (Modal::SkipAll, _) => WorkerAnswer::SkipAll,
        (Modal::RenameAll, _) => WorkerAnswer::RenameAll,
        (Modal::Rename, _) => return None,
        (Modal::Cancel, _) => WorkerAnswer::Cancel,
    })
}

/// Where a conflict's item lands under `name`: beside the taken name.
fn renamed_destination(destination: &Path, name: &str) -> PathBuf {
    destination.parent().unwrap_or(Path::new("")).join(name)
}

#[derive(Debug, PartialEq, Eq)]
enum RenameTarget {
    Free,
    /// Something has the name already: asked about, not replaced unasked.
    Taken,
    /// Not a file name: asked for again.
    Invalid,
}

fn rename_target(destination: &Path, name: &str) -> RenameTarget {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\0'])
        || name.contains(std::path::MAIN_SEPARATOR);
    if bad {
        RenameTarget::Invalid
    } else if std::fs::symlink_metadata(renamed_destination(destination, name)).is_ok() {
        RenameTarget::Taken
    } else {
        RenameTarget::Free
    }
}

/// Set a file's permission bits (the file-info dialog's switches).
fn apply_permissions(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            let mut permissions = meta.permissions();
            permissions.set_mode(mode);
            let _ = std::fs::set_permissions(path, permissions);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

impl Tool for FilesTool {
    fn panel(&mut self) -> &mut dyn Panel {
        &mut self.panel
    }

    fn panel_ref(&self) -> &dyn Panel {
        &self.panel
    }

    fn footer(&self) -> Option<String> {
        Some(
            "enter open · f3 preview · f5 copy · f6 move · f8 delete · f2 rename · f7 new folder \
             · q quit · ? help"
                .into(),
        )
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("enter", "open the file, or go into the folder"),
            ("f3, v", "preview"),
            ("f4, e", "edit"),
            ("f2, r", "rename"),
            ("f5, c", "copy"),
            ("f6, m", "move"),
            ("f7, d", "new folder"),
            ("ctrl+n, f", "new file"),
            ("f8, delete", "move to the trash, after asking"),
            ("f12, space", "file details"),
            ("insert", "select, for several files at once"),
            ("p", "pack into an archive"),
            ("ctrl+r", "read the folder again"),
            ("backspace", "to the folder above"),
            ("ctrl+f", "find files"),
            ("q", "quit"),
        ]
    }

    fn quit_keys(&self) -> QuitKeys {
        // The search bar takes typed text, and Esc there (or with entries
        // marked) belongs to the panel; `q` follows it.
        if self.panel.captures_escape() || self.running.is_some() {
            QuitKeys::CTRL_Q
        } else {
            QuitKeys {
                q: true,
                ctrl_c: false,
                ctrl_q: true,
            }
        }
    }

    fn wheel_lines(&self) -> i32 {
        3
    }

    fn handle_key(&mut self, chord: KeyChord, host: &mut HostCtx) -> Vec<PanelEvent> {
        if self.running.is_some() {
            // The folder is being changed under the panel: the only key is
            // the one that stops it.
            if chord.raw.code == KeyCode::Esc {
                self.ask_cancel();
            }
            return Vec::new();
        }
        let asked = if self.keys.matches("view", &chord.raw) {
            Asked::Preview
        } else if self.keys.matches("open_external", &chord.raw) {
            Asked::External
        } else {
            Asked::Open
        };
        let events = self.panel.handle_key(chord);
        let mut rest = Vec::with_capacity(events.len());
        for event in events {
            if let Err(event) = self.file_event(event, asked, host) {
                rest.push(event);
            }
        }
        // A key always may have changed the panel.
        rest.push(PanelEvent::NeedsRedraw);
        rest
    }

    fn on_event(&mut self, event: PanelEvent, host: &mut HostCtx) {
        // From the mouse or a tick: a double click opens like Enter.
        let _ = self.file_event(event, Asked::Open, host);
    }

    fn take_modal(&mut self) -> Option<(Box<dyn Any>, ActiveModal)> {
        if let Some((action, modal)) = self.queued.pop_front() {
            return Some((Box::new(action), modal));
        }
        while let Some((action, modal)) = self.panel.take_modal_request() {
            if let Some((action, modal)) = self.prepare(action, modal) {
                return Some((Box::new(action), modal));
            }
        }
        None
    }

    fn on_modal_result(
        &mut self,
        token: Box<dyn Any>,
        result: ModalResult<ModalOutput>,
        host: &mut HostCtx,
    ) {
        let Ok(action) = token.downcast::<PendingAction>() else {
            return;
        };
        self.dir_size = None;
        self.git_info = None;
        match result {
            ModalResult::Confirmed(value) => self.answer(*action, value, host),
            ModalResult::Cancelled => self.dismissed(*action),
        }
        host.redraw();
    }

    fn on_modal_poll(&mut self, token: &mut dyn Any, modal: &mut ActiveModal) -> bool {
        let Some(action) = token.downcast_mut::<PendingAction>() else {
            return false;
        };
        let ActiveModal::InfoAction(modal) = modal else {
            return false;
        };
        let mut changed = false;
        // A permission switch flipped in the file-info dialog applies at once.
        if let Some(mode) = modal.take_pending_permission_change() {
            let path = match &*action {
                PendingAction::ChangePermissions { file_path } => Some(file_path.clone()),
                PendingAction::GitFileAction {
                    file_path,
                    repo_path,
                    ..
                } => Some(repo_path.join(file_path)),
                PendingAction::FollowSymlink { target_path } => Some(target_path.clone()),
                _ => None,
            };
            if let Some(path) = path {
                apply_permissions(&path, mode);
                changed = true;
            }
        }
        if let Some(rx) = &self.dir_size {
            match rx.try_recv() {
                Ok(result) => {
                    let mut size = FileManager::format_size_static(result.size);
                    if let Some(n) = result.item_count {
                        size = format!("{size} ({})", termide_i18n::t().file_info_items(n));
                    }
                    modal.update_value(termide_i18n::t().file_info_size(), size);
                    self.dir_size = None;
                    changed = true;
                }
                Err(TryRecvError::Disconnected) => self.dir_size = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.git_info {
            match rx.try_recv() {
                Ok(info) => {
                    self.git_info = None;
                    let key = termide_i18n::t().file_info_git();
                    if modal.replace_placeholder(key, GIT_INFO_PLACEHOLDER, info.rows) {
                        changed = true;
                        let waiting = matches!(
                            action,
                            PendingAction::ChangePermissions { .. }
                                | PendingAction::FollowSymlink { .. }
                        );
                        if let (Some((buttons, selected, next)), true) = (info.actions, waiting) {
                            modal.set_buttons(buttons, selected);
                            *action = next;
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => self.git_info = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        changed
    }

    fn render_overlay(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        if let Some(shown) = self.progress() {
            progress::render(&shown, area, buf, theme);
        }
    }

    fn on_tick(&mut self, host: &mut HostCtx) -> bool {
        let mut changed = self.poll_operations(host);
        if let Some(running) = self.running.as_mut() {
            running.ticks += 1;
            // Keep the progress box moving, and bring it up when due.
            changed |= running.started.elapsed() >= PROGRESS_AFTER;
        }
        changed |= self.watch.tick(&mut self.panel);
        if self.panel.check_async_reload() {
            self.listed = true;
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests;
