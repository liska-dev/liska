//! What the bar, the small buttons and the menus do: one entry point,
//! [`GitStatusPanel::press`], for each action.

use std::path::PathBuf;

use termide_core::PanelEvent;

use crate::types::GroupKind;
use crate::GitStatusPanel;

/// An action of the pane, as the bar, a button or a menu names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneAction {
    /// The selection, or the cursor's row.
    Stage,
    Unstage,
    Discard,
    Ignore,
    /// Each selected file in the editor, or the cursor's file.
    OpenFiles,
    /// The cursor's file's diff.
    OpenDiff,
    CopyPaths,
    SelectAll,
    ClearSelection,
    Commit,
    /// Every file of one list.
    StageGroup(GroupKind),
    UnstageGroup,
    DiscardGroup(GroupKind),
    /// Every change of the working copy.
    StageAll,
    UnstageAll,
    DiscardAll,
    Checkout,
    ToggleFlat,
    ToggleFolds,
    Refresh,
    /// The `… More` menu.
    More,
}

impl GitStatusPanel {
    /// Carry out `action`.
    pub fn press(&mut self, action: PaneAction) -> Vec<PanelEvent> {
        self.menu = None;
        match action {
            PaneAction::Stage => self.stage_targets(),
            PaneAction::Unstage => self.unstage_targets(),
            PaneAction::Discard => self.ask_discard(),
            PaneAction::Ignore => self.ignore_targets(),
            PaneAction::OpenFiles => {
                return self
                    .target_files()
                    .into_iter()
                    .filter(|path| path.is_file())
                    .map(|path| PanelEvent::OpenFileAt {
                        path,
                        line: 0,
                        column: 0,
                    })
                    .collect();
            }
            PaneAction::OpenDiff => return self.open_file(false),
            PaneAction::CopyPaths => self.copy_paths(),
            PaneAction::SelectAll => self.mark_all(),
            PaneAction::ClearSelection => self.clear_marks(),
            PaneAction::Commit => self.open_commit(),
            PaneAction::StageGroup(kind) => self.with_group_marked(kind, Self::stage_targets),
            PaneAction::UnstageGroup => {
                self.with_group_marked(GroupKind::Staged, Self::unstage_targets)
            }
            PaneAction::DiscardGroup(kind) => self.with_group_marked(kind, Self::ask_discard),
            PaneAction::StageAll => self.do_stage_all(),
            PaneAction::UnstageAll => self.do_unstage_all(),
            PaneAction::DiscardAll => return self.initiate_revert_all(),
            PaneAction::Checkout => self.checkout_viewed(),
            PaneAction::ToggleFlat => self.toggle_flat(),
            PaneAction::ToggleFolds => self.toggle_all_folds(),
            PaneAction::Refresh => {
                self.refresh();
                self.status_message = Some((termide_i18n::t().git_refreshed().to_string(), false));
            }
            PaneAction::More => self.open_more_menu(),
        }
        Vec::new()
    }

    /// Run `action` on every file of list `kind`, then mark again what was.
    fn with_group_marked(&mut self, kind: GroupKind, action: fn(&mut Self)) {
        let kept = std::mem::take(&mut self.marked);
        let files: Vec<_> = self
            .group(kind)
            .files
            .iter()
            .map(|f| (kind, f.path.clone()))
            .collect();
        self.marked.extend(files);
        action(self);
        self.marked = kept;
    }

    /// Put the targets' paths on the clipboard, one per line.
    fn copy_paths(&mut self) {
        let paths: Vec<PathBuf> = self.targets().into_iter().map(|(_, path)| path).collect();
        if paths.is_empty() {
            return;
        }
        let text = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        let _ = termide_ui::clipboard::copy(&text);
        let what = if paths.len() == 1 {
            text.clone()
        } else {
            format!("{} paths", paths.len())
        };
        self.status_message = Some((termide_i18n::t().status_copied_fmt(&what), false));
    }

    /// The commit box, for what is staged.
    pub(crate) fn open_commit(&mut self) {
        let Some(repo) = self.work_dir() else {
            return;
        };
        let staged_count = self.staged_files.len();
        if staged_count == 0 {
            self.status_message = Some(("Nothing is staged to commit".into(), false));
            return;
        }
        let repo_name = self
            .repo_manager
            .current()
            .map(termide_git::get_repo_name)
            .unwrap_or_default();
        let branch_name = self
            .shown_branch()
            .map(str::to_string)
            .unwrap_or_else(|| termide_i18n::t().git_branch_detached().to_string());
        let modal = termide_modal::CommitModal::new(staged_count, repo_name, branch_name);
        self.modal_request = Some((
            crate::marks::PaneRequest::Pending(Box::new(termide_state::PendingAction::GitCommit {
                repo_path: repo,
            })),
            termide_modal::ActiveModal::Commit(Box::new(modal)),
        ));
    }

    /// Whether the panel shows a branch checked out in no working copy:
    /// it can be checked out, and there are no files to act on.
    pub fn shows_unchecked_branch(&self) -> bool {
        self.viewing_unchecked_branch()
    }
}
