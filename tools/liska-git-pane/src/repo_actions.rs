//! What the pane does with the repository beyond its files: push, pull,
//! sync, fetch and publish (run by the host, see [`crate::remote`]),
//! switching and creating branches, the stash, and a merge to abort.

use std::path::PathBuf;

use termide_modal::{ActiveModal, ChoiceModal, ConfirmModal, InputModal};

use crate::marks::PaneRequest;
use crate::remote::{self, RemoteOp};
use crate::types::GitOpDone;
use crate::GitStatusPanel;

/// A switch git refused because of changes in the way: stash them first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchPlan {
    pub name: String,
    /// New files are in the way too: they go into the stash as well.
    pub untracked: bool,
}

impl GitStatusPanel {
    /// The operation with a remote the pane asks for, and the working copy
    /// to run it in, for the host to take.
    pub fn take_remote(&mut self) -> Option<(PathBuf, RemoteOp)> {
        self.pending_remote.take()
    }

    /// The host says what runs: "Pushing", or nothing any more.
    pub fn set_remote_busy(&mut self, doing: Option<&'static str>) {
        self.remote_busy = doing;
    }

    /// The branch's upstream, `origin/main`, if it has one.
    pub fn upstream(&self) -> Option<&str> {
        self.upstream.as_deref()
    }

    pub fn remotes(&self) -> &[String] {
        &self.remotes
    }

    /// The working copy shown, for the host.
    pub fn shown_dir(&self) -> Option<PathBuf> {
        self.work_dir()
    }

    /// Ask the host to run `op`. A push or sync of a branch with no
    /// upstream publishes it instead.
    pub(crate) fn ask_remote(&mut self, op: RemoteOp) {
        if let Some(doing) = self.remote_busy {
            self.status_message = Some((format!("{doing}… esc cancels it"), false));
            return;
        }
        if self.viewing_unchecked_branch() {
            return;
        }
        let Some(dir) = self.work_dir() else {
            return;
        };
        if self.remotes.is_empty() {
            self.status_message = Some(("This repository has no remote".into(), false));
            return;
        }
        if self.upstream.is_none() {
            match op {
                RemoteOp::Push | RemoteOp::Sync => {
                    self.ask_publish();
                    return;
                }
                RemoteOp::Pull => {
                    let text = "This branch is not on a remote yet: publish it first";
                    self.status_message = Some((text.into(), false));
                    return;
                }
                _ => {}
            }
        }
        self.pending_remote = Some((dir, op));
    }

    /// Publish the branch: to its one remote, or to the one the user picks.
    pub(crate) fn ask_publish(&mut self) {
        if self.remote_busy.is_some() || self.viewing_unchecked_branch() {
            return;
        }
        if !self.on_a_branch() {
            self.status_message = Some(("Only a branch can be published".into(), false));
            return;
        }
        match self.remotes.as_slice() {
            [] => self.status_message = Some(("This repository has no remote".into(), false)),
            [one] => {
                let one = one.clone();
                self.publish_to(one);
            }
            many => {
                let branch = self.shown_branch().unwrap_or_default().to_string();
                let mut buttons = many.to_vec();
                buttons.push("Cancel".into());
                let modal = ChoiceModal::new(
                    "Publish branch",
                    Some(format!(
                        "Push {branch} to which remote? It becomes its upstream."
                    )),
                    buttons,
                );
                self.modal_request = Some((
                    PaneRequest::Publish(many.to_vec()),
                    ActiveModal::Choice(Box::new(modal)),
                ));
            }
        }
    }

    /// Whether the working copy is on a branch, not on a commit alone
    /// (a detached HEAD).
    pub(crate) fn on_a_branch(&self) -> bool {
        self.shown_branch().is_some_and(|branch| branch != "HEAD")
    }

    /// Ask for `op` as a key would: for the host, after a commit.
    pub fn request_remote(&mut self, op: RemoteOp) {
        self.ask_remote(op);
    }

    /// The menu of the remote, under the sync button: `p`, then one key.
    pub(crate) fn open_remote_menu(&mut self) {
        use crate::menu::{Menu, MenuItem};
        use crate::PaneAction;
        if self.viewing_unchecked_branch() {
            return;
        }
        if self.remotes.is_empty() {
            self.status_message = Some(("This repository has no remote".into(), false));
            return;
        }
        let item = |label: &str, key: &'static str, action: PaneAction| MenuItem {
            label: label.to_string(),
            key,
            action,
        };
        let mut items = Vec::new();
        if self.upstream.is_some() {
            items.push(item("Sync: pull, then push", "s", PaneAction::Sync));
            items.push(item("Pull ↓", "d", PaneAction::Pull));
            items.push(item("Push ↑", "u", PaneAction::Push));
        } else if self.on_a_branch() {
            items.push(item("Publish branch ↑", "u", PaneAction::Publish));
        }
        items.push(item("Fetch", "f", PaneAction::Fetch));
        self.menu = Some(Menu {
            items,
            cursor: 0,
            // Under the button at the end of the top row.
            at: (u16::MAX, self.selector_y.saturating_add(1)),
            upwards: false,
            area: ratatui::layout::Rect::default(),
            scroll: 0,
        });
    }

    /// A box with git's own words: an error too long for the bar.
    pub(crate) fn show_error(&mut self, title: &str, text: &str) {
        let lines = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| (String::new(), line.trim_end().to_string()))
            .collect();
        let modal = termide_modal::InfoModal::new(title, lines);
        self.modal_request = Some((PaneRequest::Notice, ActiveModal::Info(Box::new(modal))));
    }

    /// Publish the branch to `remote`.
    pub fn publish_to(&mut self, remote: String) {
        if let Some(dir) = self.work_dir() {
            self.pending_remote = Some((dir, RemoteOp::Publish(remote)));
        }
    }

    /// Commit with the box's message, then push or sync.
    pub(crate) fn commit_then(&mut self, then: RemoteOp) {
        self.commit_then = Some(then);
        self.commit_message(false);
    }

    /// The branch list, from the keyboard.
    pub(crate) fn open_branches(&mut self) {
        self.menu = None;
        self.repo_dropdown_open = false;
        self.reset_repo_filter();
        self.current_section = crate::types::Section::BranchSelector;
        self.branch_dropdown_open = true;
        self.dropdown_cursor = self.shown_branch_index();
        self.dropdown_scroll = 0;
    }

    /// Ask the name of a new branch.
    pub(crate) fn ask_branch_name(&mut self) {
        let modal = InputModal::new("Create branch", "Name of the new branch:");
        self.modal_request = Some((
            PaneRequest::CreateBranch,
            ActiveModal::Input(Box::new(modal)),
        ));
    }

    /// A new branch named `name` from where the working copy is, switched
    /// to; the changes come along.
    pub fn create_branch(&mut self, name: String) {
        let name = name.trim().to_string();
        let Some(dir) = self.work_dir() else {
            return;
        };
        if let Err(e) = remote::check_branch_name(&dir, &name) {
            self.status_message = Some((e, true));
            return;
        }
        if self.git_op.is_some() {
            return;
        }
        let notice = format!("Created branch {name} and switched to it");
        self.start_git_op(
            "Creating branch",
            move || remote::create_branch(&dir, &name),
            GitOpDone::Plain {
                notice,
                failed: "Create branch",
            },
        );
    }

    /// The branch at `idx` of the list, picked: switched to, or, when it is
    /// checked out in another working copy (or the pane shows one), shown.
    pub(crate) fn pick_branch(&mut self, idx: usize) -> Vec<termide_core::PanelEvent> {
        let Some(name) = self.branches.get(idx).cloned() else {
            return Vec::new();
        };
        if self.shown_branch() == Some(name.as_str()) {
            return Vec::new();
        }
        if self.viewed.is_some()
            || self.worktrees.contains_key(&name)
            || self.branch.as_deref() == Some(name.as_str())
        {
            return self.view_branch(idx);
        }
        self.switch_branch(name);
        Vec::new()
    }

    /// Switch the working copy to branch `name`, a remote one with a local
    /// branch made for it. Changes in the way make git refuse; the pane
    /// then offers to stash them first.
    pub(crate) fn switch_branch(&mut self, name: String) {
        if self.git_op.is_some() {
            return;
        }
        let Some(dir) = self.work_dir() else {
            return;
        };
        let branch = name.clone();
        self.start_git_op(
            termide_i18n::t().busy_switching_branch(),
            move || termide_git::checkout_branch(&dir, &branch),
            GitOpDone::Checkout {
                name,
                stashed: false,
            },
        );
    }

    /// Git refused to switch to `name`: offer to stash the changes in the
    /// way first.
    pub(crate) fn ask_stash_and_switch(&mut self, name: String, untracked: bool) {
        let what = if untracked {
            "Your changes and new files"
        } else {
            "Your changes"
        };
        let question = format!(
            "{what} would be overwritten by switching to {name}.\n\n\
             Stash them and switch? Pop stash in More brings them back."
        );
        let modal = ConfirmModal::new("Stash and switch", &question);
        self.modal_request = Some((
            PaneRequest::StashAndSwitch(Box::new(SwitchPlan { name, untracked })),
            ActiveModal::Confirm(Box::new(modal)),
        ));
    }

    /// Stash the changes, then switch, as the user agreed.
    pub fn stash_and_switch(&mut self, plan: SwitchPlan) {
        if self.git_op.is_some() {
            return;
        }
        let Some(dir) = self.work_dir() else {
            return;
        };
        let SwitchPlan { name, untracked } = plan;
        let branch = name.clone();
        self.start_git_op(
            termide_i18n::t().busy_switching_branch(),
            move || {
                let message = format!("Liska: before switching to {branch}");
                remote::stash(&dir, &message, untracked)?;
                termide_git::checkout_branch(&dir, &branch)
            },
            GitOpDone::Checkout {
                name,
                stashed: true,
            },
        );
    }

    /// Put the changes to known files away in the stash; new files stay.
    pub(crate) fn stash_changes(&mut self) {
        if self.git_op.is_some() {
            return;
        }
        let Some(dir) = self.work_dir() else {
            return;
        };
        self.start_git_op(
            "Stashing",
            move || remote::stash(&dir, "", false),
            GitOpDone::Plain {
                notice: "Changes stashed".into(),
                failed: "Stash",
            },
        );
    }

    /// Bring the last stashed changes back; `pop` drops them from the
    /// stash too.
    pub(crate) fn unstash(&mut self, pop: bool) {
        if self.git_op.is_some() {
            return;
        }
        let Some(dir) = self.work_dir() else {
            return;
        };
        let (notice, failed) = if pop {
            ("Stash popped", "Pop stash")
        } else {
            ("Stash applied", "Apply stash")
        };
        self.start_git_op(
            "Unstashing",
            move || remote::unstash(&dir, pop),
            GitOpDone::Plain {
                notice: notice.into(),
                failed,
            },
        );
    }

    /// Give up the merge or rebase that waits for its conflicts.
    pub(crate) fn abort_stopped(&mut self) {
        let (Some(what), Some(dir)) = (self.stopped, self.work_dir()) else {
            return;
        };
        if self.git_op.is_some() {
            return;
        }
        let (notice, failed) = match what {
            remote::Stopped::Merge => ("Merge aborted", "Abort merge"),
            remote::Stopped::Rebase => ("Rebase aborted", "Abort rebase"),
        };
        self.start_git_op(
            "Aborting",
            move || remote::abort(&dir, what),
            GitOpDone::Plain {
                notice: notice.into(),
                failed,
            },
        );
    }

    /// Whether a merge or a rebase waits, for the host's offer after a pull.
    pub fn is_stopped(&self) -> bool {
        self.stopped.is_some()
    }

    /// Give up the waiting merge or rebase, from the host: right after a
    /// pull, before the pane has read the status again.
    pub fn abort_merge(&mut self) {
        if self.stopped.is_none() {
            self.stopped = self.work_dir().and_then(|dir| remote::stopped(&dir));
        }
        self.abort_stopped();
    }
}

impl GitStatusPanel {
    /// The button at the end of the top row: `[Sync ↓1 ↑2]`, `[Publish]`,
    /// or what runs, which is not a button. `None` with no remote.
    pub(crate) fn sync_button_label(&self) -> Option<(String, Option<crate::PaneAction>)> {
        if self.remotes.is_empty() || self.viewing_unchecked_branch() || self.work_dir().is_none() {
            return None;
        }
        if let Some(doing) = self.remote_busy {
            return Some((format!("{doing}…"), None));
        }
        if self.upstream.is_none() {
            return self
                .on_a_branch()
                .then(|| ("[Publish]".to_string(), Some(crate::PaneAction::Publish)));
        }
        let mut label = "[Sync".to_string();
        if self.behind > 0 {
            label.push_str(&format!(" ↓{}", self.behind));
        }
        if self.ahead > 0 {
            label.push_str(&format!(" ↑{}", self.ahead));
        }
        label.push(']');
        Some((label, Some(crate::PaneAction::Sync)))
    }
}
