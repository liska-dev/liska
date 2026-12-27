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
    /// Commit with the box's message, or go to the box when it is empty.
    Commit,
    /// Commit with the box's message now.
    CommitMessage,
    /// Amend the last commit.
    Amend,
    /// The `▾` menu beside the button.
    CommitMenu,
    /// Leave the message box; it keeps what is written.
    LeaveMessage,
    /// Every file of one list.
    StageGroup(GroupKind),
    UnstageGroup,
    DiscardGroup(GroupKind),
    /// Every change of the working copy.
    StageAll,
    UnstageAll,
    DiscardAll,
    Checkout,
    /// The menu of the remote: `p`.
    Remote,
    /// With the remote.
    Pull,
    Push,
    Sync,
    Fetch,
    Publish,
    /// Commit, then push or sync.
    CommitAndPush,
    CommitAndSync,
    /// The branch list, to switch.
    Branches,
    CreateBranch,
    Stash,
    PopStash,
    ApplyStash,
    /// Give up the merge or rebase that waits for its conflicts.
    AbortMerge,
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
            PaneAction::Commit => {
                if self.writing_message() || !self.message_text().trim().is_empty() {
                    self.commit_message(false);
                } else {
                    self.start_writing();
                }
            }
            PaneAction::CommitMessage => self.commit_message(false),
            PaneAction::Amend => self.commit_message(true),
            PaneAction::CommitMenu => self.open_commit_menu(),
            PaneAction::LeaveMessage => self.stop_writing(),
            PaneAction::StageGroup(kind) => self.with_group_marked(kind, Self::stage_targets),
            PaneAction::UnstageGroup => {
                self.with_group_marked(GroupKind::Staged, Self::unstage_targets)
            }
            PaneAction::DiscardGroup(kind) => self.with_group_marked(kind, Self::ask_discard),
            PaneAction::StageAll => self.do_stage_all(),
            PaneAction::UnstageAll => self.do_unstage_all(),
            PaneAction::DiscardAll => return self.initiate_revert_all(),
            PaneAction::Checkout => self.checkout_viewed(),
            PaneAction::Remote => self.open_remote_menu(),
            PaneAction::Pull => self.ask_remote(crate::remote::RemoteOp::Pull),
            PaneAction::Push => self.ask_remote(crate::remote::RemoteOp::Push),
            PaneAction::Sync => self.ask_remote(crate::remote::RemoteOp::Sync),
            PaneAction::Fetch => self.ask_remote(crate::remote::RemoteOp::Fetch),
            PaneAction::Publish => self.ask_publish(),
            PaneAction::CommitAndPush => self.commit_then(crate::remote::RemoteOp::Push),
            PaneAction::CommitAndSync => self.commit_then(crate::remote::RemoteOp::Sync),
            PaneAction::Branches => self.open_branches(),
            PaneAction::CreateBranch => self.ask_branch_name(),
            PaneAction::Stash => self.stash_changes(),
            PaneAction::PopStash => self.unstash(true),
            PaneAction::ApplyStash => self.unstash(false),
            PaneAction::AbortMerge => self.abort_stopped(),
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

    /// Whether the panel shows a branch checked out in no working copy:
    /// it can be checked out, and there are no files to act on.
    pub fn shows_unchecked_branch(&self) -> bool {
        self.viewing_unchecked_branch()
    }
}
