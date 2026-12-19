//! `liska-tools diff [--staged] <path>`: a read-only diff of one file.
//!
//! The diff text comes from `termide-git` (hardened: no external diff, no
//! textconv, no filter from the repository's configuration) and is shown by
//! termide's `GitDiffPanel` in its "given diff" mode, which never runs git
//! and cannot stage or discard. An untracked file is shown as all added,
//! built here from the file's content. A deleted file shows as all removed.
//!
//! The view follows the file and the index: both are checked by modification
//! time twice a second and the diff is re-read on a worker when one moved.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::KeyCode;
use termide_core::{KeyChord, Panel, PanelEvent};
use termide_git as git;
use termide_panel_git_diff::GitDiffPanel;

use crate::core_link::{self, OpenKind, OpenRequest, Opened};
use crate::git::MessagePanel;
use crate::host::{HostCtx, Tool};

/// How often the file and the index are checked for a change.
const WATCH_EVERY: Duration = Duration::from_millis(500);

/// An untracked file larger than this is not read to be shown as added.
const MAX_UNTRACKED_BYTES: u64 = 8 * 1024 * 1024;

pub struct DiffOptions {
    /// Show what is staged (index against `HEAD`) rather than what is not
    /// (working tree against the index).
    pub staged: bool,
}

/// The repository holding `path` and `path` relative to it. The file need
/// not exist (it may be deleted); the directories above it are followed to
/// where they really are, the file's own name is kept as given.
pub fn locate(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let path = std::path::absolute(path).ok()?;
    let name = path.file_name()?.to_os_string();
    // The deepest directory above the file that still exists.
    let mut dir = path.parent()?;
    let mut below = Vec::new();
    while !dir.is_dir() {
        below.push(dir.file_name()?.to_os_string());
        dir = dir.parent()?;
    }
    let root = git::find_repo_root(dir)?;
    let mut full = dunce::canonicalize(dir).ok()?;
    full.extend(below.iter().rev());
    full.push(name);
    let rel = full
        .strip_prefix(&root)
        .or_else(|_| path.strip_prefix(&root))
        .ok()?;
    Some((root.clone(), rel.to_path_buf()))
}

/// `path` as git writes it in a diff header.
fn header_path(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

/// A unified diff that adds the whole of `content` as `rel`.
fn all_added(rel: &Path, content: &[u8]) -> String {
    let name = header_path(rel);
    let mut out = format!("diff --git a/{name} b/{name}\nnew file mode 100644\n");
    if content.iter().take(8000).any(|&b| b == 0) {
        out.push_str(&format!("Binary files /dev/null and b/{name} differ\n"));
        return out;
    }
    let text = String::from_utf8_lossy(content);
    let count = text.lines().count();
    if count == 0 {
        return out;
    }
    out.push_str(&format!(
        "--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,{count} @@\n"
    ));
    for line in text.lines() {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The unified diff of `rel` in `repo`: staged, or not staged. Empty when
/// the file has no such changes. Runs git: call it off the event loop once
/// the pane is up.
pub fn unified(repo: &Path, rel: &Path, staged: bool) -> String {
    let text = git::get_file_diff(repo, rel, staged).unwrap_or_default();
    if staged || !text.trim().is_empty() {
        return text;
    }
    // git's diff says nothing about a file it does not track.
    let untracked = git::get_unstaged_files(repo)
        .iter()
        .any(|f| f.untracked && f.path == rel);
    if !untracked {
        return text;
    }
    let full = repo.join(rel);
    match std::fs::metadata(&full) {
        Ok(meta) if meta.len() > MAX_UNTRACKED_BYTES => {
            let name = header_path(rel);
            format!(
                "diff --git a/{name} b/{name}\nnew file mode 100644\n\
                 --- /dev/null\n+++ b/{name}\n@@ -0,0 +1,1 @@\n\
                 +(untracked file of {} MB: too large to show)\n",
                meta.len() / (1024 * 1024)
            )
        }
        Ok(_) => std::fs::read(&full)
            .map(|content| all_added(rel, &content))
            .unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Modification time and size: enough to notice a write without reading.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Where the working copy at `root` keeps its index and `HEAD`: `.git`, or
/// for a linked worktree or submodule the directory its `.git` file names.
fn git_dir(root: &Path) -> PathBuf {
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return dot_git;
    }
    std::fs::read_to_string(&dot_git)
        .ok()
        .and_then(|text| {
            let named = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
            Some(root.join(named))
        })
        .unwrap_or(dot_git)
}

enum View {
    Diff(Box<GitDiffPanel>),
    Message(MessagePanel),
}

/// What the diff depends on, as last seen.
#[derive(PartialEq)]
struct Stamps {
    file: Stamp,
    index: Stamp,
    head: Stamp,
}

/// How an "open" request is carried out; replaced in tests.
type Opener = Box<dyn FnMut(&OpenRequest) -> io::Result<Opened>>;

pub struct DiffTool {
    view: View,
    repo: PathBuf,
    rel: PathBuf,
    staged: bool,
    git_dir: PathBuf,
    /// The diff on screen.
    text: String,
    stamps: Stamps,
    checked: Instant,
    /// A re-read under way.
    loading: Option<Receiver<String>>,
    /// The file or index moved while a re-read ran: read once more.
    again: bool,
    opener: Opener,
}

impl DiffTool {
    /// The diff of `path`. A path in no repository gives a pane that says
    /// so; a directory is an error.
    pub fn open(path: &Path, options: DiffOptions) -> anyhow::Result<Self> {
        let absolute = std::path::absolute(path)?;
        if absolute.is_dir() {
            anyhow::bail!(
                "{}: is a directory (diff takes one file)",
                absolute.display()
            );
        }
        let located = if git::is_available() {
            locate(&absolute)
        } else {
            None
        };
        let Some((repo, rel)) = located else {
            let why = if git::is_available() {
                format!("{} is not in a git repository.", absolute.display())
            } else {
                "git is not installed, or not on PATH.".to_string()
            };
            return Ok(Self {
                view: View::Message(MessagePanel::new(
                    "diff",
                    vec![why, String::new(), "Press any key to close.".into()],
                )),
                repo: PathBuf::new(),
                rel: PathBuf::new(),
                staged: options.staged,
                git_dir: PathBuf::new(),
                text: String::new(),
                stamps: Stamps {
                    file: None,
                    index: None,
                    head: None,
                },
                checked: Instant::now(),
                loading: None,
                again: false,
                opener: Box::new(core_link::open),
            });
        };
        let git_dir = git_dir(&repo);
        let mut tool = Self {
            view: View::Message(MessagePanel::new("diff", Vec::new())),
            staged: options.staged,
            git_dir,
            text: String::new(),
            stamps: Stamps {
                file: None,
                index: None,
                head: None,
            },
            checked: Instant::now(),
            loading: None,
            again: false,
            opener: Box::new(core_link::open),
            repo,
            rel,
        };
        tool.stamps = tool.read_stamps();
        // Before the pane is up there is no event loop to keep free, and the
        // first frame is then the diff itself.
        tool.text = unified(&tool.repo, &tool.rel, tool.staged);
        let panel = GitDiffPanel::from_unified(tool.repo.clone(), tool.heading(), &tool.text);
        tool.view = View::Diff(Box::new(panel));
        Ok(tool)
    }

    /// Replace how "open" requests are carried out (tests record them).
    pub fn set_opener(&mut self, opener: impl FnMut(&OpenRequest) -> io::Result<Opened> + 'static) {
        self.opener = Box::new(opener);
    }

    /// Whether the file has changes of the kind shown.
    pub fn has_changes(&self) -> bool {
        !self.text.trim().is_empty()
    }

    /// Whether a re-read of the diff is under way.
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    fn heading(&self) -> String {
        let side = if self.staged { "staged" } else { "not staged" };
        let none = if self.has_changes() {
            ""
        } else {
            ": no changes"
        };
        format!("{} ({side}){none}", self.rel.display())
    }

    fn read_stamps(&self) -> Stamps {
        Stamps {
            file: stamp(&self.repo.join(&self.rel)),
            index: stamp(&self.git_dir.join("index")),
            head: stamp(&self.git_dir.join("HEAD")),
        }
    }

    fn start_load(&mut self) {
        if self.loading.is_some() {
            self.again = true;
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (repo, rel, staged) = (self.repo.clone(), self.rel.clone(), self.staged);
        std::thread::spawn(move || {
            let _ = tx.send(unified(&repo, &rel, staged));
        });
        self.loading = Some(rx);
    }

    /// Take a finished re-read. Answers whether the screen changed.
    fn poll_load(&mut self) -> bool {
        let Some(rx) = self.loading.as_ref() else {
            return false;
        };
        let text = match rx.try_recv() {
            Ok(text) => Some(text),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        self.loading = None;
        if std::mem::take(&mut self.again) {
            self.start_load();
        }
        let Some(text) = text.filter(|text| *text != self.text) else {
            return false;
        };
        self.text = text;
        let heading = self.heading();
        if let View::Diff(panel) = &mut self.view {
            panel.set_unified(Some(heading), &self.text);
        }
        true
    }

    fn ask_edit(&mut self, path: PathBuf, host: &mut HostCtx) {
        if !path.is_file() {
            host.status(format!("{} is not there to edit", path.display()));
            return;
        }
        match (self.opener)(&OpenRequest::new(path.clone(), OpenKind::Edit)) {
            Ok(Opened::InCore) => {}
            Ok(Opened::ReplacePending) => host.quit(),
            Err(e) => host.error(format!(
                "Could not ask Liska to open {}: {e}",
                path.display()
            )),
        }
    }
}

impl Tool for DiffTool {
    fn panel(&mut self) -> &mut dyn Panel {
        match &mut self.view {
            View::Diff(panel) => panel.as_mut(),
            View::Message(panel) => panel,
        }
    }

    fn panel_ref(&self) -> &dyn Panel {
        match &self.view {
            View::Diff(panel) => panel.as_ref(),
            View::Message(panel) => panel,
        }
    }

    fn footer(&self) -> Option<String> {
        matches!(self.view, View::Diff(_))
            .then(|| "read-only diff · e edit · q quit · ? help".to_string())
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        if !matches!(self.view, View::Diff(_)) {
            return &[];
        }
        &[
            ("up, down, wheel", "scroll"),
            ("e", "edit the file"),
            ("q", "quit"),
        ]
    }

    fn wheel_lines(&self) -> i32 {
        3
    }

    fn handle_key(&mut self, chord: KeyChord, host: &mut HostCtx) -> Vec<PanelEvent> {
        let key = chord.raw;
        if matches!(self.view, View::Diff(_))
            && key.modifiers.is_empty()
            && key.code == KeyCode::Char('e')
        {
            self.ask_edit(self.repo.join(&self.rel), host);
            return Vec::new();
        }
        self.panel().handle_key(chord)
    }

    fn on_event(&mut self, event: PanelEvent, host: &mut HostCtx) {
        // The panel's own "edit" key.
        if let PanelEvent::OpenFile(path) = event {
            self.ask_edit(path, host);
        }
    }

    fn on_tick(&mut self, _host: &mut HostCtx) -> bool {
        if !matches!(self.view, View::Diff(_)) {
            return false;
        }
        if self.checked.elapsed() >= WATCH_EVERY {
            self.checked = Instant::now();
            let now = self.read_stamps();
            if now != self.stamps {
                self.stamps = now;
                self.start_load();
            }
        }
        self.poll_load()
    }
}

#[cfg(test)]
mod tests;
