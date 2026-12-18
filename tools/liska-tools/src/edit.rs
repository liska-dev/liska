//! `liska-tools edit [--line N] <file>`: the file editor.
//!
//! termide's `Editor` panel, with this module standing in for the parts of
//! termide's application shell the editor leans on: Save As and the other
//! prompts, the clipboard keys, quitting over unsaved work, noticing that
//! the file or the repository changed on disk, and the background polling
//! behind the git change markers.
//!
//! What the shell also does and this module deliberately does not: it never
//! creates an `LspManager`, never starts a language server or a debug
//! adapter, and has no outline, agent or remote-file support. Editor actions
//! that would ask the shell for one of those are answered with a
//! "not available in Liska" message ([`EditTool::refuse_unavailable`]).
//!
//! Nothing here runs a program from the folder being edited. The only
//! children are `git`, through termide-git's hardened commands, and the
//! core's own CLI (`core_link`).

use std::any::Any;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{bail, Context};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use termide_config::Config;
use termide_core::{CommandResult, HotkeyTable, KeyChord, Panel, PanelCommand, PanelEvent};
use termide_modal::{ActiveModal, ChoiceModal, ConfirmModal, InputModal, ModalOutput, ModalResult};
use termide_panel_editor::{Editor, EditorConfig};
use termide_state::PendingAction;

use crate::core_link::CoreLink;
use crate::host::{HostCtx, QuitKeys, Tool};

/// How often the file and the repository are looked at for outside changes.
const WATCH_EVERY: Duration = Duration::from_millis(500);

/// How long the modified state must hold before the core is told. Typing a
/// letter and undoing it at once tells the core nothing.
const DIRTY_DEBOUNCE: Duration = Duration::from_millis(300);

/// How long leaving waits for the core's CLI to take the last report.
const EXIT_REPORT_WAIT: Duration = Duration::from_millis(300);

const NO_LSP: &str = "Language servers are not available in Liska";
const NO_DEBUG: &str = "The debugger is not available in Liska";
const NO_AGENT: &str = "Sending to an agent is not available in Liska";
const NO_VIEW: &str = "This view is not available in Liska";

pub const SAVE_AS_TITLE: &str = "Save As";
pub const UNSAVED_TITLE: &str = "Unsaved changes";
pub const CONFLICT_TITLE: &str = "File changed on disk";
pub const BUTTON_SAVE: &str = "Save";
pub const BUTTON_OVERWRITE: &str = "Overwrite";
pub const BUTTON_DISCARD: &str = "Discard";
pub const BUTTON_CANCEL: &str = "Cancel";
pub const BUTTON_RELOAD: &str = "Reload";
pub const BUTTON_KEEP: &str = "Keep mine";

#[derive(Debug, Clone, Default)]
pub struct EditOptions {
    /// 1-based line to put the cursor on.
    pub line: Option<usize>,
}

/// What a dialog of the editor's was about, handed back with its answer.
enum Prompt {
    /// The path to save under; `then_quit` when asked on the way out.
    SaveAs {
        directory: PathBuf,
        then_quit: bool,
    },
    /// Whether to replace the file already at `path`.
    Replace {
        path: PathBuf,
        then_quit: bool,
    },
    /// Save / Discard / Cancel on quitting with unsaved changes.
    Quit,
    /// Reload / Keep mine: the file changed under unsaved changes.
    ExternalChange,
    GotoLine,
    TabSize,
}

/// Size and modification time: what tells that a file was rewritten.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Tells the core whether the pane holds unsaved changes
/// (`tool-state --dirty`), one CLI run at a time and never waiting for it.
struct DirtyReport {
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
    fn new(link: Option<CoreLink>) -> Self {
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

    /// Called every tick with the buffer's modified state.
    fn poll(&mut self, dirty: bool) {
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

    /// On the way out: the pane holds nothing unsaved any more.
    fn finish(&mut self) {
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

/// Set by SIGTERM and SIGHUP: the core ending the pane, or the terminal
/// going away. The editor then leaves without asking and without saving.
fn stop_flag() -> Arc<AtomicBool> {
    static FLAG: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();
    FLAG.get_or_init(|| {
        let flag = Arc::new(AtomicBool::new(false));
        #[cfg(unix)]
        for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
            let _ = signal_hook::flag::register(signal, Arc::clone(&flag));
        }
        flag
    })
    .clone()
}

pub struct EditTool {
    editor: Editor,
    /// The file named on the command line while it does not exist yet: the
    /// first save creates it.
    new_file: Option<PathBuf>,
    /// The keys termide's shell, not the editor, acts on.
    keys: HotkeyTable,
    dirty: DirtyReport,
    stop: Arc<AtomicBool>,
    last_watch: Instant,
    /// The file as last seen on disk.
    disk: Stamp,
    /// The repository's index and HEAD as last seen, for the change markers.
    git_dir: Option<PathBuf>,
    git_stamp: (Stamp, Stamp),
    /// The Reload / Keep mine question is on screen.
    asking_external: bool,
    /// "Keep mine" was answered: the next save overwrites the file on disk.
    keep_mine: bool,
}

impl EditTool {
    pub fn open(path: &Path, options: EditOptions) -> anyhow::Result<Self> {
        Self::open_with_link(path, options, CoreLink::from_env())
    }

    /// As [`EditTool::open`], reporting unsaved state through `link`.
    pub fn open_with_link(
        path: &Path,
        options: EditOptions,
        link: Option<CoreLink>,
    ) -> anyhow::Result<Self> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if path.is_dir() {
            bail!("{} is a directory", path.display());
        }
        let exists = std::fs::symlink_metadata(&path).is_ok();
        let mut editor = if exists {
            Editor::open_file_with_config(path.clone(), EditorConfig::default())
                .with_context(|| format!("cannot open {}", path.display()))?
        } else {
            let mut editor = Editor::with_config(EditorConfig {
                initial_directory: path.parent().map(Path::to_path_buf),
                ..EditorConfig::default()
            });
            editor.set_syntax_from_path(&path);
            editor
        };
        if let Some(line) = options.line {
            editor.reveal_line(line.saturating_sub(1));
        }

        let mut config = Config::default();
        config.normalize();
        let mut keys = HotkeyTable::new();
        keys.insert("copy", &config.general.keybindings.copy);
        keys.insert("cut", &config.general.keybindings.cut);
        keys.insert("paste", &config.general.keybindings.paste);
        keys.insert("save", &config.editor.keybindings.save);

        // The editor builds its key table when it is first drawn; build it
        // now, so that it also answers keys before that.
        let theme = termide_theme::Theme::get_by_name(&config.general.theme);
        editor.prepare_render(theme, &Arc::new(config));

        let mut tool = Self {
            editor,
            new_file: (!exists).then(|| path.clone()),
            keys,
            dirty: DirtyReport::new(link),
            stop: stop_flag(),
            last_watch: Instant::now(),
            disk: stamp(&path),
            git_dir: None,
            git_stamp: (None, None),
            asking_external: false,
            keep_mine: false,
        };
        // Breakpoints termide left in its own store for this file are not
        // Liska's to show.
        tool.drop_breakpoints();
        tool.find_git_dir();
        Ok(tool)
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// The file edited: the one open, or the one the first save creates.
    pub fn path(&self) -> Option<&Path> {
        self.editor.file_path().or(self.new_file.as_deref())
    }

    fn is_modified(&mut self) -> (bool, bool) {
        match self
            .editor
            .handle_command(PanelCommand::GetModificationStatus)
        {
            CommandResult::ModificationStatus {
                is_modified,
                has_external_change,
            } => (is_modified, has_external_change),
            _ => (false, false),
        }
    }

    fn find_git_dir(&mut self) {
        let dir = self
            .editor
            .file_path()
            .and_then(termide_git::find_repo_root)
            .map(|root| root.join(".git"))
            .filter(|git| git.is_dir());
        self.git_stamp = Self::git_stamps(dir.as_deref());
        self.git_dir = dir;
    }

    fn git_stamps(dir: Option<&Path>) -> (Stamp, Stamp) {
        match dir {
            Some(dir) => (stamp(&dir.join("index")), stamp(&dir.join("HEAD"))),
            None => (None, None),
        }
    }

    /// Remove every breakpoint mark. Returns whether there was one.
    fn drop_breakpoints(&mut self) -> bool {
        if self.editor.breakpoint_lines().is_empty() {
            return false;
        }
        self.editor.buffer_mut().set_line_marks(std::iter::empty());
        self.editor.sync_breakpoints();
        true
    }

    /// Take back what the editor left for the application shell to pass to a
    /// language server or the debugger, and say that there is none. Folding
    /// is the exception: without a server it folds by indentation.
    fn refuse_unavailable(&mut self, host: &mut HostCtx) -> bool {
        let editor = &mut self.editor;
        if editor.take_folding_request() {
            editor.request_folding_ranges(None);
            host.redraw();
        }
        let lsp = [
            editor.take_hover_request().is_some(),
            editor.take_definition_request().is_some(),
            editor.take_references_request().is_some(),
            editor.take_rename_request().is_some(),
            editor.take_completion_request().is_some(),
            editor.take_code_action_request(),
        ];
        // Remote saves cannot be asked for (no VFS manager is ever set), and
        // nothing raises the save or edit gates; drop whatever is there.
        let _ = editor.take_pending_upload();
        let _ = editor.take_gated_save();
        let _ = editor.take_gated_edit();
        let _ = editor.take_config_update();
        if lsp.contains(&true) {
            host.status(NO_LSP);
            return true;
        }
        if self.drop_breakpoints() {
            host.status(NO_DEBUG);
            return true;
        }
        false
    }

    /// After anything that may have written the file: remember what is on
    /// disk now, so the watcher does not take our own save for a change.
    fn after_input(&mut self, host: &mut HostCtx) {
        if !self.editor.take_saved_paths().is_empty() {
            self.saved();
        }
        self.refuse_unavailable(host);
    }

    fn saved(&mut self) {
        self.new_file = None;
        self.keep_mine = false;
        self.disk = self.editor.file_path().and_then(stamp);
        if self.git_dir.is_none() {
            self.find_git_dir();
        }
    }

    /// Write the buffer to its file, creating a new file on its first save.
    /// `force` overwrites a file that changed on disk.
    fn save(&mut self, force: bool) -> anyhow::Result<()> {
        if let Some(path) = self
            .new_file
            .clone()
            .filter(|_| !self.editor.has_file_path())
        {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("cannot create {}", parent.display()))?;
            }
            self.editor.save_file_as(path)?;
        } else if force {
            // `Some` would be a remote upload; there are no remote files.
            let _ = self.editor.force_save()?;
        } else {
            let _ = self.editor.save()?;
        }
        let _ = self.editor.take_saved_paths();
        self.saved();
        Ok(())
    }

    fn save_as(&mut self, path: PathBuf, then_quit: bool, host: &mut HostCtx) {
        match self.editor.save_file_as(path.clone()) {
            Ok(()) => {
                self.editor.set_syntax_from_path(&path);
                let _ = self.editor.take_saved_paths();
                self.saved();
                self.find_git_dir();
                if then_quit {
                    host.quit();
                } else {
                    host.status(format!("Saved {}", path.display()));
                }
            }
            Err(e) => host.error(format!("Cannot save {}: {e:#}", path.display())),
        }
    }

    fn ask_save_as(&mut self, directory: PathBuf, then_quit: bool, host: &mut HostCtx) {
        let (token, modal) = self.save_as_prompt(directory, then_quit);
        host.open_modal(token, modal);
    }

    fn save_as_prompt(&self, directory: PathBuf, then_quit: bool) -> (Box<dyn Any>, ActiveModal) {
        let suggested = self
            .path()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| directory.join("untitled.txt"));
        let modal = InputModal::with_default(SAVE_AS_TITLE, "", suggested.display().to_string());
        (
            Box::new(Prompt::SaveAs {
                directory,
                then_quit,
            }),
            ActiveModal::Input(Box::new(modal)),
        )
    }

    /// Ctrl+Q: leave, asking first when there is unsaved work.
    fn request_quit(&mut self, host: &mut HostCtx) {
        if self.editor.needs_close_confirmation().is_none() {
            host.quit();
            return;
        }
        let (modified, external) = self.is_modified();
        if !modified {
            // Only the disk moved on; nothing of the user's is lost.
            host.quit();
            return;
        }
        let (title, message, save) = if external {
            (
                CONFLICT_TITLE,
                "The file changed on disk and has unsaved changes here.",
                BUTTON_OVERWRITE,
            )
        } else {
            (UNSAVED_TITLE, "Save changes before closing?", BUTTON_SAVE)
        };
        let modal = ChoiceModal::new(
            title,
            Some(message.to_string()),
            vec![save.into(), BUTTON_DISCARD.into(), BUTTON_CANCEL.into()],
        );
        host.open_modal(Box::new(Prompt::Quit), ActiveModal::Choice(Box::new(modal)));
    }

    fn answer_quit(&mut self, choice: usize, host: &mut HostCtx) {
        match choice {
            0 => {
                if !self.editor.has_file_path() && self.new_file.is_none() {
                    let directory = std::env::current_dir().unwrap_or_else(|_| "/".into());
                    self.ask_save_as(directory, true, host);
                    return;
                }
                // The dialog named the conflict, if any: saving overwrites.
                match self.save(true) {
                    Ok(()) => host.quit(),
                    Err(e) => host.error(format!("Cannot save: {e:#}")),
                }
            }
            1 => host.quit(),
            _ => {}
        }
    }

    /// Look at the file and the repository on disk.
    fn watch(&mut self, host: &mut HostCtx) {
        if let Some(path) = self.editor.file_path().map(Path::to_path_buf) {
            let now = stamp(&path);
            if now != self.disk {
                self.disk = now;
                self.keep_mine = false;
                // The editor reloads an unmodified buffer by itself and
                // flags a modified one; it also refreshes the markers.
                self.editor.handle_command(PanelCommand::OnFsUpdate {
                    changed_path: &path,
                });
                host.redraw();
                let (modified, external) = self.is_modified();
                if modified && external && !self.asking_external {
                    self.asking_external = true;
                    let modal = ChoiceModal::new(
                        CONFLICT_TITLE,
                        Some("Reload it and lose the changes made here?".to_string()),
                        vec![BUTTON_RELOAD.into(), BUTTON_KEEP.into()],
                    );
                    host.open_modal(
                        Box::new(Prompt::ExternalChange),
                        ActiveModal::Choice(Box::new(modal)),
                    );
                }
            }
        }
        let git = Self::git_stamps(self.git_dir.as_deref());
        if git != self.git_stamp {
            self.git_stamp = git;
            if let Some(root) = self.git_dir.as_deref().and_then(Path::parent) {
                self.editor.handle_command(PanelCommand::OnGitUpdate {
                    repo_paths: &[root],
                });
            }
        }
    }

    fn goto_line(&mut self, text: &str) {
        // "line" or "line:column", 1-based.
        let mut parts = text.trim().splitn(2, ':');
        let Some(Ok(line)) = parts.next().map(|s| s.trim().parse::<usize>()) else {
            return;
        };
        if line == 0 {
            return;
        }
        let column = parts
            .next()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&c| c > 0)
            .map_or(0, |c| c - 1);
        self.editor.reveal_line(line - 1);
        if column > 0 {
            self.editor.goto_position(line - 1, column);
        }
    }
}

fn is_ctrl(key: &KeyEvent, c: char) -> bool {
    key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char(c)
}

impl Tool for EditTool {
    fn panel(&mut self) -> &mut dyn Panel {
        &mut self.editor
    }

    fn panel_ref(&self) -> &dyn Panel {
        &self.editor
    }

    fn title(&self) -> String {
        // The editor's own title carries the modified mark, the
        // changed-on-disk note and the search count.
        match (&self.new_file, self.editor.has_file_path()) {
            (Some(path), false) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into(),
                );
                let modified = if self.editor.buffer_is_modified() {
                    "*"
                } else {
                    ""
                };
                format!("{name}{modified} [new]")
            }
            _ => self.editor.title(),
        }
    }

    fn footer(&self) -> Option<String> {
        self.editor.is_read_only().then(|| "read-only".to_string())
    }

    fn footer_right(&self) -> Option<String> {
        let info = self.editor.get_editor_info();
        Some(format!(
            "{} · {}:{}",
            info.file_type, info.line, info.column
        ))
    }

    fn quit_keys(&self) -> QuitKeys {
        // Every key belongs to the text; Ctrl+Q is taken in `handle_key`,
        // where unsaved work can be asked about.
        QuitKeys {
            q: false,
            ctrl_c: false,
            ctrl_q: false,
        }
    }

    fn wheel_lines(&self) -> i32 {
        1
    }

    fn handle_key(&mut self, chord: KeyChord, host: &mut HostCtx) -> Vec<PanelEvent> {
        let key = chord.raw;
        if is_ctrl(&key, 'q') {
            self.request_quit(host);
            return Vec::new();
        }
        // The clipboard keys are the shell's in termide: it asks the panel,
        // and a panel with nothing to copy lets the key through.
        for (action, command) in [
            ("copy", PanelCommand::Copy),
            ("cut", PanelCommand::Cut),
            ("paste", PanelCommand::Paste),
        ] {
            if self.keys.matches(action, &key) {
                if let CommandResult::Handled(true) = self.editor.handle_command(command) {
                    host.redraw();
                    self.after_input(host);
                    return Vec::new();
                }
                break;
            }
        }
        if self.keys.matches("save", &key) && !self.editor.is_read_only() {
            // Two saves the editor cannot do alone: the first one of a file
            // that does not exist yet, and one over a file that changed on
            // disk after "Keep mine".
            let first = self.new_file.is_some() && !self.editor.has_file_path();
            if first || self.keep_mine {
                match self.save(self.keep_mine) {
                    Ok(()) => {
                        if let Some(path) = self.editor.file_path() {
                            host.status(format!("Saved {}", path.display()));
                        }
                    }
                    Err(e) => host.error(format!("Cannot save: {e:#}")),
                }
                return Vec::new();
            }
        }
        if is_ctrl(&key, 'g') && !self.editor.captures_escape() {
            return self.editor.handle_status_action("goto_line");
        }
        let events = self.editor.handle_key(chord);
        self.after_input(host);
        events
    }

    fn on_event(&mut self, event: PanelEvent, host: &mut HostCtx) {
        let message = match event {
            PanelEvent::StartDebug { .. }
            | PanelEvent::ConfigureDebug { .. }
            | PanelEvent::ClearBreakpoints => NO_DEBUG,
            PanelEvent::RestartLanguageServer { .. }
            | PanelEvent::OpenDiagnosticsPanel
            | PanelEvent::OpenFileAtLsp { .. }
            | PanelEvent::OpenFileAt { .. } => NO_LSP,
            PanelEvent::SendToAgent(_) => NO_AGENT,
            PanelEvent::SwapActiveToMarkdown(_)
            | PanelEvent::SwapActiveToMermaid(_)
            | PanelEvent::SwapActiveToHtml(_)
            | PanelEvent::SwapActiveToCsv(_)
            | PanelEvent::SwapActiveToHex(_) => NO_VIEW,
            PanelEvent::StopEditingUnsaved(_) => "Save or reload before leaving edit mode",
            _ => return,
        };
        host.status(message);
    }

    fn take_modal(&mut self) -> Option<(Box<dyn Any>, ActiveModal)> {
        let (action, modal) = self.editor.take_modal_request()?;
        match action {
            // termide's Save As box browses folders and has an "executable"
            // switch; a one-line path is all this needs.
            PendingAction::SaveFileAs { directory } => Some(self.save_as_prompt(directory, false)),
            PendingAction::GotoLine => Some((Box::new(Prompt::GotoLine), modal)),
            PendingAction::ChangeEditorTabSize => Some((Box::new(Prompt::TabSize), modal)),
            _ => None,
        }
    }

    fn on_modal_result(
        &mut self,
        token: Box<dyn Any>,
        result: ModalResult<ModalOutput>,
        host: &mut HostCtx,
    ) {
        let Ok(prompt) = token.downcast::<Prompt>() else {
            return;
        };
        let prompt = *prompt;
        if matches!(prompt, Prompt::ExternalChange) {
            self.asking_external = false;
        }
        let ModalResult::Confirmed(value) = result else {
            // Dismissing "Reload / Keep mine" keeps the text, as it must;
            // saving it over the file is still asked about on the way out.
            return;
        };
        match prompt {
            Prompt::SaveAs {
                directory,
                then_quit,
            } => {
                let Some(text) = value.get::<String>().map(|t| t.trim().to_string()) else {
                    return;
                };
                if text.is_empty() {
                    return;
                }
                let typed = termide_ui::expand_tilde(&text);
                let path = if typed.is_absolute() {
                    typed
                } else {
                    directory.join(typed)
                };
                let same = self.editor.file_path() == Some(path.as_path());
                if !same && std::fs::symlink_metadata(&path).is_ok() {
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into(),
                    );
                    let modal = ConfirmModal::new(SAVE_AS_TITLE, format!("Replace {name}?"))
                        .defaulting_to_no();
                    host.open_modal(
                        Box::new(Prompt::Replace { path, then_quit }),
                        ActiveModal::Confirm(Box::new(modal)),
                    );
                    return;
                }
                self.save_as(path, then_quit, host);
            }
            Prompt::Replace { path, then_quit } => {
                if value.get::<bool>().copied().unwrap_or(false) {
                    self.save_as(path, then_quit, host);
                }
            }
            Prompt::Quit => {
                if let Some(&choice) = value.get::<usize>() {
                    self.answer_quit(choice, host);
                }
            }
            Prompt::ExternalChange => match value.get::<usize>() {
                Some(0) => match self.editor.reload_from_disk() {
                    Ok(()) => {
                        self.drop_breakpoints();
                        self.disk = self.editor.file_path().and_then(stamp);
                        host.status("Reloaded from disk");
                    }
                    Err(e) => host.error(format!("Cannot reload: {e:#}")),
                },
                Some(1) => {
                    self.keep_mine = true;
                    host.status("Keeping your changes; saving overwrites the file on disk");
                }
                _ => {}
            },
            Prompt::GotoLine => {
                if let Some(text) = value.get::<String>() {
                    self.goto_line(text);
                }
            }
            Prompt::TabSize => {
                let size = value.get::<String>().and_then(|t| t.trim().parse().ok());
                if let Some(size) = size {
                    let size: usize = size;
                    self.editor.set_tab_size_override(Some(size.clamp(1, 16)));
                }
            }
        }
        host.redraw();
    }

    fn on_tick(&mut self, host: &mut HostCtx) -> bool {
        if self.stop.load(Ordering::Relaxed) {
            // Told to end: no questions, no save. Saves are atomic, so the
            // file on disk is whole whatever was in progress.
            host.quit();
            return false;
        }
        let mut changed = false;
        // The change markers: a diff waits for a pause in typing, and
        // results come back from worker threads.
        self.editor
            .handle_command(PanelCommand::CheckPendingGitDiff);
        // Outside a repository the answer is "no markers": nothing to draw.
        changed |= self
            .editor
            .handle_command(PanelCommand::CheckGitDiffReceiver)
            .needs_redraw()
            && self.git_dir.is_some();
        if self.last_watch.elapsed() >= WATCH_EVERY {
            self.last_watch = Instant::now();
            self.watch(host);
        }
        // A click can ask for the same things a key can.
        changed |= self.refuse_unavailable(host);
        let (modified, _) = self.is_modified();
        self.dirty.poll(modified);
        changed
    }
}

impl Drop for EditTool {
    fn drop(&mut self) {
        self.dirty.finish();
    }
}

#[cfg(test)]
mod tests;
