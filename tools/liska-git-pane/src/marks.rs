//! Files marked for an action, and what an action takes: the marked files,
//! or the row under the cursor when none are.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use termide_modal::{ActionButton, ActiveModal, ConfirmModal, InfoActionModal};

use crate::types::GroupKind;
use crate::GitStatusPanel;

/// How many files each action would take, for the bar and the menus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActionCounts {
    /// Files marked; 0 when the actions take the cursor's row.
    pub marked: usize,
    pub stage: usize,
    pub unstage: usize,
    pub discard: usize,
    /// New files, which `.gitignore` can name.
    pub ignore: usize,
}

/// What a discard throws away, worked out before asking: files git knows,
/// staged (with their letter) or not, and new files, which are deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardPlan {
    /// The working copy.
    pub repo: PathBuf,
    pub staged: Vec<(PathBuf, char)>,
    pub unstaged: Vec<PathBuf>,
    /// New files and wholly new folders, to delete.
    pub untracked: Vec<PathBuf>,
    /// How many new files `untracked` holds, its folders counted out.
    pub untracked_files: usize,
    /// Every change of the working copy: git is asked for all at once
    /// rather than for each file.
    pub all: bool,
}

impl DiscardPlan {
    /// Changes to files git knows.
    pub fn tracked(&self) -> usize {
        self.staged.len() + self.unstaged.len()
    }
}

/// What the answer to a discard question means.
pub const DISCARD_TRACKED: &str = "tracked";
pub const DISCARD_ALL: &str = "all";

/// A question the panel asks through its host, and what the answer is for.
pub enum PaneRequest {
    /// termide's own: the commit box, the file properties, a revert.
    Pending(Box<termide_state::PendingAction>),
    /// Discard the files of the plan; the answer says whether new files go.
    Discard(Box<DiscardPlan>),
    /// Commit as planned, once the user agreed: to stage first, or to amend
    /// a pushed commit.
    Commit(Box<crate::message::CommitPlan>),
    /// A box that only says something: an error in git's words.
    Notice,
    /// Publish the branch to one of these remotes: the answer's index.
    Publish(Vec<String>),
    /// Make a branch of the name typed in the answer.
    CreateBranch,
    /// Stash the changes in the way and switch, once the user agreed.
    StashAndSwitch(Box<crate::repo_actions::SwitchPlan>),
}

fn files(n: usize) -> String {
    if n == 1 {
        "1 file".to_string()
    } else {
        format!("{n} files")
    }
}

fn new_files(n: usize) -> String {
    if n == 1 {
        "1 new file".to_string()
    } else {
        format!("{n} new files")
    }
}

impl GitStatusPanel {
    /// Mark the files of the cursor's row, or unmark them when all are
    /// marked; then move down a row.
    pub(crate) fn toggle_mark_at_cursor(&mut self) {
        let files = self.cursor_files();
        if files.is_empty() {
            return;
        }
        if files.iter().all(|f| self.marked.contains(f)) {
            for f in &files {
                self.marked.remove(f);
            }
        } else {
            self.marked.extend(files);
        }
        // Down a row, but not out of the list from its last row.
        if self.cursor < self.last_selectable_line() {
            self.handle_down_key();
        }
    }

    /// Mark the files of the cursor's row.
    pub(crate) fn mark_cursor(&mut self) {
        let files = self.cursor_files();
        self.marked.extend(files);
    }

    /// Mark the files of every row from `from` to `to`, both included.
    pub(crate) fn mark_rows(&mut self, from: usize, to: usize) {
        let (low, high) = (from.min(to), from.max(to));
        let keep = self.cursor;
        for row in low..=high.min(self.total_virtual_lines().saturating_sub(1)) {
            self.cursor = row;
            if !matches!(self.get_selection(), Some(crate::Selection::Header(_))) {
                self.mark_cursor();
            }
        }
        self.cursor = keep;
    }

    /// Mark every file of every list.
    pub(crate) fn mark_all(&mut self) {
        for kind in GroupKind::ALL {
            let files: Vec<_> = self
                .group(kind)
                .files
                .iter()
                .map(|f| (kind, f.path.clone()))
                .collect();
            self.marked.extend(files);
        }
    }

    /// The full paths of what the actions take.
    pub fn target_files(&self) -> Vec<PathBuf> {
        let Some(dir) = self.work_dir() else {
            return Vec::new();
        };
        self.targets()
            .into_iter()
            .map(|(_, path)| dir.join(path))
            .collect()
    }

    /// Whether any file is marked.
    pub fn has_marks(&self) -> bool {
        !self.marked.is_empty()
    }

    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    /// What the actions take: the marked files, in the lists' order, or the
    /// files of the cursor's row.
    pub(crate) fn targets(&self) -> Vec<(GroupKind, PathBuf)> {
        if self.marked.is_empty() {
            return self.cursor_files();
        }
        let sorted: BTreeSet<&(GroupKind, PathBuf)> = self.marked.iter().collect();
        sorted.into_iter().cloned().collect()
    }

    /// Whether `path` of list `kind` is a new file.
    fn is_untracked(&self, kind: GroupKind, path: &Path) -> bool {
        self.group(kind)
            .files
            .iter()
            .any(|f| f.path == path && f.untracked)
    }

    /// The status letter of `path` in list `kind`.
    fn status_of(&self, kind: GroupKind, path: &Path) -> char {
        self.group(kind)
            .files
            .iter()
            .find(|f| f.path == path)
            .map_or('M', |f| f.status)
    }

    /// The paths of the targets in the lists `kinds`.
    pub(crate) fn target_paths(&self, kinds: &[GroupKind]) -> Vec<PathBuf> {
        self.targets()
            .into_iter()
            .filter(|(kind, _)| kinds.contains(kind))
            .map(|(_, path)| path)
            .collect()
    }

    /// The new files among the targets, folded into their wholly new folder
    /// when all of its files are there: `(files, folders, file count)`.
    fn new_targets(&self) -> (Vec<PathBuf>, Vec<PathBuf>, usize) {
        let new: Vec<PathBuf> = self
            .targets()
            .into_iter()
            .filter(|(kind, path)| self.is_untracked(*kind, path))
            .map(|(_, path)| path)
            .collect();
        let count = new.len();
        let all_new: Vec<&PathBuf> = self
            .unstaged_files
            .iter()
            .filter(|f| f.untracked)
            .map(|f| &f.path)
            .collect();
        let mut folders: Vec<PathBuf> = self
            .untracked_dirs
            .iter()
            .filter(|dir| {
                let under: Vec<&&PathBuf> = all_new.iter().filter(|p| p.starts_with(dir)).collect();
                !under.is_empty() && under.iter().all(|p| new.contains(p))
            })
            .cloned()
            .collect();
        folders.sort();
        let files = new
            .into_iter()
            .filter(|p| !folders.iter().any(|dir| p.starts_with(dir)))
            .collect();
        (files, folders, count)
    }

    /// How many files each action would take now.
    pub fn action_counts(&self) -> ActionCounts {
        let targets = self.targets();
        let count = |kinds: &[GroupKind]| targets.iter().filter(|(k, _)| kinds.contains(k)).count();
        ActionCounts {
            marked: self.marked.len(),
            stage: count(&[GroupKind::Merge, GroupKind::Changes, GroupKind::Untracked]),
            unstage: count(&[GroupKind::Staged]),
            discard: count(&[GroupKind::Staged, GroupKind::Changes, GroupKind::Untracked]),
            ignore: targets
                .iter()
                .filter(|(kind, path)| self.is_untracked(*kind, path))
                .count(),
        }
    }

    /// Stage the targets that can be: changes, new files, conflicts.
    pub fn stage_targets(&mut self) {
        let files =
            self.target_paths(&[GroupKind::Merge, GroupKind::Changes, GroupKind::Untracked]);
        self.marked.clear();
        let t = termide_i18n::t();
        self.execute_git_op(
            files,
            termide_git::stage_files,
            t.git_staged_header(),
            t.busy_staging(),
        );
    }

    /// Unstage the staged targets.
    pub fn unstage_targets(&mut self) {
        let files = self.target_paths(&[GroupKind::Staged]);
        self.marked.clear();
        let t = termide_i18n::t();
        self.execute_git_op(
            files,
            termide_git::unstage_files,
            t.git_unstaged_header(),
            t.busy_unstaging(),
        );
    }

    /// The plan for discarding the targets; `None` when there is nothing.
    pub(crate) fn discard_plan(&self) -> Option<DiscardPlan> {
        let repo = self.work_dir()?;
        let targets = self.targets();
        let staged: Vec<(PathBuf, char)> = targets
            .iter()
            .filter(|(kind, _)| *kind == GroupKind::Staged)
            .map(|(kind, path)| (path.clone(), self.status_of(*kind, path)))
            .collect();
        let unstaged: Vec<PathBuf> = targets
            .iter()
            .filter(|(kind, path)| *kind == GroupKind::Changes && !self.is_untracked(*kind, path))
            .map(|(_, path)| path.clone())
            .collect();
        let (files, folders, untracked_files) = self.new_targets();
        let untracked: Vec<PathBuf> = folders.into_iter().chain(files).collect();
        let plan = DiscardPlan {
            repo,
            staged,
            unstaged,
            untracked,
            untracked_files,
            all: false,
        };
        (plan.tracked() + plan.untracked_files > 0).then_some(plan)
    }

    /// Ask before discarding the targets: plainly for changes, more strongly
    /// for new files, which are deleted, and with a choice when both are.
    pub fn ask_discard(&mut self) {
        let Some(plan) = self.discard_plan() else {
            return;
        };
        let (tracked, new) = (plan.tracked(), plan.untracked_files);
        let modal = if new == 0 {
            let message = if tracked == 1 {
                let one = plan
                    .staged
                    .first()
                    .map(|(p, _)| p)
                    .or(plan.unstaged.first())
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                format!("Discard the changes to {one}?\n\nThis cannot be undone.")
            } else {
                format!(
                    "Discard the changes in {}?\n\nThis cannot be undone.",
                    files(tracked)
                )
            };
            ActiveModal::Confirm(Box::new(ConfirmModal::new("Discard changes", &message)))
        } else if tracked == 0 {
            let message = format!(
                "Delete {}?\n\nThey are not in git and will be lost for good.",
                new_files(new)
            );
            ActiveModal::Confirm(Box::new(ConfirmModal::new("Delete new files", &message)))
        } else {
            let lines = vec![
                (
                    String::new(),
                    format!("Changes to {}: discarded.", files(tracked)),
                ),
                (
                    String::new(),
                    format!("{}: kept, unless you delete them too.", new_files(new)),
                ),
                (
                    String::new(),
                    "New files are not in git and cannot be brought back.".into(),
                ),
            ];
            let buttons = vec![
                ActionButton::new(format!("Discard {tracked} changes"), DISCARD_TRACKED),
                ActionButton::new(format!("Also delete {}", new_files(new)), DISCARD_ALL),
                ActionButton::new("Cancel", "cancel"),
            ];
            let modal = InfoActionModal::new("Discard changes".to_string(), lines, buttons)
                .with_selected_button(2);
            ActiveModal::InfoAction(Box::new(modal))
        };
        self.modal_request = Some((PaneRequest::Discard(Box::new(plan)), modal));
    }

    /// Add the new files among the targets to `.gitignore`: each file, or
    /// its wholly new folder when all of that folder's files are targets.
    pub fn ignore_targets(&mut self) {
        let Some(repo) = self.work_dir() else {
            return;
        };
        let (files, folders, count) = self.new_targets();
        if count == 0 {
            self.status_message = Some(("Only new files can be added to .gitignore".into(), false));
            return;
        }
        match crate::ops::add_to_gitignore(&repo, &files, &folders) {
            Ok(0) => {
                self.status_message = Some((".gitignore names them already".into(), false));
            }
            Ok(lines) => {
                let what = if lines == 1 { "1 line" } else { "lines" };
                let message = if lines == 1 {
                    format!("Added {what} to .gitignore")
                } else {
                    format!("Added {lines} {what} to .gitignore")
                };
                self.status_message = Some((message, false));
                self.marked.clear();
                self.refresh();
            }
            Err(error) => self.status_message = Some((error, true)),
        }
    }
}
