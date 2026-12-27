//! Type definitions for Git Status Panel.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::tree;

/// Grouped tree state for one file section (unstaged or staged).
pub(crate) struct FileTree {
    pub tree: Vec<tree::TreeNode>,
    pub visible: Vec<usize>,
    pub prefixes: Vec<String>,
    /// Per-node `(status, untracked)`, indexed like `tree`. For directories
    /// this is the aggregate over descendants, computed once when the tree is
    /// (re)derived so rendering never re-walks the subtree per frame.
    pub node_status: Vec<(char, bool)>,
    /// Per-node count of the files under it, for a folded folder's
    /// "· N files"; 0 for a file.
    pub file_counts: Vec<usize>,
    /// Folders follow this, but for those the user flipped by hand: a
    /// folder a refresh brings follows the last fold-all.
    pub all_folded: bool,
    pub flipped: HashSet<PathBuf>,
    /// Folders that start folded: those git calls wholly new.
    pub closed_by_default: HashSet<PathBuf>,
}

impl FileTree {
    pub fn new() -> Self {
        Self {
            tree: Vec::new(),
            visible: Vec::new(),
            prefixes: Vec::new(),
            node_status: Vec::new(),
            file_counts: Vec::new(),
            all_folded: false,
            flipped: HashSet::new(),
            closed_by_default: HashSet::new(),
        }
    }

    /// Whether the folder at `dir` is open unless flipped by hand.
    fn open_by_default(&self, dir: &Path) -> bool {
        !self.all_folded && !self.closed_by_default.contains(dir)
    }

    /// Whether the folder at `dir` shows what it holds.
    pub fn is_open(&self, dir: &Path) -> bool {
        self.open_by_default(dir) != self.flipped.contains(dir)
    }

    /// Open or fold the folder at `dir` from now on.
    pub fn set_open(&mut self, dir: &Path, open: bool) {
        if open == self.open_by_default(dir) {
            self.flipped.remove(dir);
        } else {
            self.flipped.insert(dir.to_path_buf());
        }
    }

    /// Whether any folder in the tree is open.
    pub fn any_open(&self) -> bool {
        self.tree
            .iter()
            .any(|node| matches!(node.kind, tree::TreeNodeKind::Directory { expanded: true }))
    }

    /// Open or fold every folder, now and when a refresh brings new ones.
    pub fn set_all_open(&mut self, open: bool) {
        self.all_folded = !open;
        self.flipped.clear();
        if open {
            // Wholly new folders open too, until the next fold-all.
            self.flipped.extend(self.closed_by_default.iter().cloned());
        }
        for node in &mut self.tree {
            if let tree::TreeNodeKind::Directory { expanded } = &mut node.kind {
                *expanded = open;
            }
        }
        self.recompute_visible();
    }

    /// Recompute `visible`, `prefixes`, and `node_status` from the current
    /// `tree`.
    pub fn recompute_visible(&mut self) {
        self.visible = tree::compute_visible_nodes(&self.tree);
        self.prefixes = tree::compute_tree_prefixes(&self.tree, &self.visible);
        self.node_status = self
            .tree
            .iter()
            .enumerate()
            .map(|(i, node)| match node.kind {
                tree::TreeNodeKind::Directory { .. } => tree::aggregate_dir_status(&self.tree, i),
                tree::TreeNodeKind::File {
                    status, untracked, ..
                } => (status, untracked),
            })
            .collect();
        self.file_counts = (0..self.tree.len())
            .map(|i| match self.tree[i].kind {
                tree::TreeNodeKind::Directory { .. } => {
                    tree::collect_files_under(&self.tree, i).len()
                }
                tree::TreeNodeKind::File { .. } => 0,
            })
            .collect();
    }
}

/// A list of the pane, in the order shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GroupKind {
    /// Files with conflicts, while a merge waits.
    Merge,
    Staged,
    /// Changes not staged; new files too, unless they have their own list.
    Changes,
    /// New files, when the setting gives them their own list.
    Untracked,
}

impl GroupKind {
    pub const ALL: [GroupKind; 4] = [
        GroupKind::Merge,
        GroupKind::Staged,
        GroupKind::Changes,
        GroupKind::Untracked,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// The list's name, as its header shows it.
    pub fn title(self) -> &'static str {
        match self {
            GroupKind::Merge => "Merge Changes",
            GroupKind::Staged => "Staged Changes",
            GroupKind::Changes => "Changes",
            GroupKind::Untracked => "Untracked Changes",
        }
    }
}

/// Where new files are listed (`[git] untracked` in Liska's settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UntrackedMode {
    /// In Changes, marked `U`, as VS Code does by default.
    #[default]
    Mixed,
    /// In a list of their own.
    Separate,
    /// Not at all.
    Hidden,
}

/// One changed file of a list.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Relative to the working copy's top.
    pub path: PathBuf,
    /// Git's letter: M, A, D, R, C, or U for a conflict.
    pub status: char,
    /// Not known to git yet.
    pub untracked: bool,
}

/// A list: its files and the tree they are shown as.
pub(crate) struct Group {
    pub files: Vec<Entry>,
    pub tree: FileTree,
}

/// A row of the files area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    Header(GroupKind),
    /// A node of the list's tree: its index in `visible`.
    Node(GroupKind, usize),
}

/// Section of the Git Status panel
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Repository selector
    RepoSelector,
    /// Branch selector
    BranchSelector,
    /// The commit message box.
    Message,
    /// Files list (both unstaged and staged)
    Files,
    /// Action buttons
    Buttons,
}

/// What the cursor is on in the files area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// A list's header.
    Header(GroupKind),
    /// A folder: its index in the list's tree.
    Dir(GroupKind, usize),
    /// A file: its index in the list's files.
    File(GroupKind, usize),
}

impl Selection {
    pub fn group(self) -> GroupKind {
        match self {
            Selection::Header(kind) | Selection::Dir(kind, _) | Selection::File(kind, _) => kind,
        }
    }
}

/// Button in the Git Status panel
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Stage all unstaged files
    StageAll,
    /// Unstage all staged files
    UnstageAll,
    /// Revert all local changes (with confirmation)
    RevertAll,
    /// Check the viewed branch out into the main copy
    Checkout,
    /// Open Git Log panel
    Log,
    /// Show all diffs in Git Diff panel
    Diff,
    Commit,
    Pull,
    Push,
    /// Push operation in progress (shows spinner, click cancels)
    Pushing,
    /// Pull operation in progress (shows spinner, click cancels)
    Pulling,
    /// Initialize a new git repository
    Init,
    /// Open stash panel — contains the stash count
    Stash(usize),
}

impl Button {
    /// Get the label for this button
    pub fn label(&self, spinner_frame: usize) -> String {
        let t = termide_i18n::t();
        let spinner = termide_config::constants::SPINNER_FRAMES
            [spinner_frame % termide_config::constants::SPINNER_FRAMES.len()];
        match self {
            Button::StageAll => t.git_stage_all_btn().to_string(),
            Button::UnstageAll => t.git_unstage_all_btn().to_string(),
            Button::RevertAll => t.git_revert_all_btn().to_string(),
            Button::Checkout => t.git_checkout_btn().to_string(),
            Button::Log => t.git_log_btn().to_string(),
            Button::Diff => t.git_action_diff().to_string(),
            Button::Commit => t.git_action_commit().to_string(),
            Button::Pull => t.git_action_pull().to_string(),
            Button::Push => t.git_action_push().to_string(),
            Button::Pushing => {
                format!("{} {}", spinner, t.git_pushing())
            }
            Button::Pulling => {
                format!("{} {}", spinner, t.git_pulling())
            }
            Button::Init => t.git_action_init().to_string(),
            Button::Stash(n) => format!("{} ({})", t.git_stash_button(), n),
        }
    }
}

/// A git command the panel started (stage, unstage, a branch checkout),
/// running on a worker so the interface stays live.
pub(crate) struct GitOp {
    /// What the status bar's busy indicator calls it.
    pub label: &'static str,
    pub started: std::time::Instant,
    pub rx: std::sync::mpsc::Receiver<Result<(), String>>,
    pub done: GitOpDone,
}

/// How a panel git command's end is reported.
pub(crate) enum GitOpDone {
    /// Files staged or unstaged: `action` names it, `count` files.
    Files { action: String, count: usize },
    /// Branch `name` checked out; the changes in the way were stashed
    /// first when `stashed`.
    Checkout { name: String, stashed: bool },
    /// Anything else: `notice` when it worked, git's words after `failed`
    /// when not.
    Plain {
        notice: String,
        failed: &'static str,
    },
}
