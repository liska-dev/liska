//! Async git-status refresh, state recomputation, and file-tree rebuilding.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use termide_git::{self as git, StagedFile, UnstagedFile};

use crate::tree;
use crate::types::{Entry, GroupKind, Row, Selection, UntrackedMode};
use crate::GitStatusPanel;

/// Snapshot returned by the background refresh worker. All the git
/// commands the panel needs for a render run on the worker thread; the
/// UI thread just swaps these fields into place when the result is
/// ready, so the panel never blocks on a slow `git status --porcelain`
/// over a large repository.
pub(crate) struct GitStatusRefreshResult {
    /// The `viewed` branch the worker was started for; a result for another
    /// one is stale.
    pub(crate) requested: Option<String>,
    pub(crate) branch: Option<String>,
    pub(crate) branches: Vec<String>,
    /// `requested`, dropped when it is gone or is the main copy's branch now.
    pub(crate) viewed: Option<String>,
    pub(crate) worktrees: HashMap<String, PathBuf>,
    pub(crate) ahead: usize,
    pub(crate) behind: usize,
    pub(crate) unstaged_files: Vec<UnstagedFile>,
    pub(crate) staged_files: Vec<StagedFile>,
    /// The branch's upstream, if it has one.
    pub(crate) upstream: Option<String>,
    pub(crate) remotes: Vec<String>,
    /// A merge or rebase waiting for its conflicts.
    pub(crate) stopped: Option<crate::remote::Stopped>,
    /// The folders git calls wholly new.
    pub(crate) untracked_dirs: HashSet<PathBuf>,
    pub(crate) stash_count: usize,
}

/// The working copy that shows `viewed`: its linked worktree, or the main
/// copy `repo` when no branch is viewed. `None` when `viewed` is checked out
/// nowhere.
pub(crate) fn resolve_work_dir(
    repo: &Path,
    viewed: Option<&str>,
    worktrees: &HashMap<String, PathBuf>,
) -> Option<PathBuf> {
    match viewed {
        None => Some(repo.to_path_buf()),
        Some(branch) => worktrees.get(branch).cloned(),
    }
}

impl GitStatusPanel {
    /// Trigger a refresh of git status.
    ///
    /// Returns immediately; the heavy `git status` / `git branch` /
    /// `git rev-list` commands run on a worker thread and the result is
    /// folded in by `tick()` via [`Self::poll_refresh`]. The panel
    /// stays in `is_loading` state until then.
    /// Reset all displayed git state to empty. Used when no repository is
    /// selected — e.g. the current repo's `.git` was just deleted — so stale
    /// files, branch and counts don't linger in the panel.
    pub(crate) fn clear_git_state(&mut self) {
        self.branch = None;
        self.branches.clear();
        self.viewed = None;
        self.worktrees.clear();
        self.ahead = 0;
        self.behind = 0;
        self.unstaged_files.clear();
        self.staged_files.clear();
        self.untracked_dirs.clear();
        self.marked.clear();
        self.stash_count = 0;
        self.upstream = None;
        self.remotes.clear();
        self.stopped = None;
        self.rebuild_trees();
        self.cursor = 0;
    }

    pub fn refresh(&mut self) {
        self.start_refresh(true);
    }

    /// [`Self::refresh`] without the loading spinner in the title: for a
    /// panel collapsed to its title or parked with its project, whose counts
    /// catch up on their own.
    pub(crate) fn refresh_quietly(&mut self) {
        self.start_refresh(false);
    }

    fn start_refresh(&mut self, show_loading: bool) {
        // Coalesce: a worker is already running, so mark that one more pass is
        // needed when it finishes rather than spawning a parallel worker (and a
        // fresh batch of git subprocesses) for every queued event.
        if self.refresh_rx.is_some() {
            self.refresh_pending = true;
            self.refresh_pending_loud |= show_loading;
            return;
        }
        // Not while the panel's own git command moves files: its end asks.
        if self.git_op.is_some() {
            self.refresh_pending = true;
            self.refresh_pending_loud |= show_loading;
            self.is_loading |= show_loading;
            return;
        }
        // Whatever was queued is answered by the pass that starts now.
        self.refresh_pending = false;
        let show_loading = std::mem::take(&mut self.refresh_pending_loud) || show_loading;
        self.is_loading = show_loading;

        let repo = match self.repo_manager.current() {
            Some(r) => r.to_path_buf(),
            None => {
                // Try to re-discover repos (e.g. after external `git init`)
                if self.repo_manager.update(&self.initial_paths) {
                    if let Some(r) = self.repo_manager.current() {
                        r.to_path_buf()
                    } else {
                        // No repo to show — drop any stale file list.
                        self.clear_git_state();
                        self.is_loading = false;
                        return;
                    }
                } else {
                    self.clear_git_state();
                    self.is_loading = false;
                    return;
                }
            }
        };

        // Replace any in-flight refresh — `try_recv` on the old
        // receiver will start returning Disconnected, which `poll_refresh`
        // treats as "nothing to apply" so the new worker's result wins.
        let (tx, rx) = std::sync::mpsc::channel();
        self.refresh_rx = Some(rx);
        let requested = self.viewed.clone();
        std::thread::spawn(move || {
            let branch = git::get_current_branch(&repo);
            let list = git::get_branch_list(&repo);
            let worktrees = git::linked_worktrees(&repo, &list);
            let viewed = requested.clone().filter(|name| {
                Some(name) != branch.as_ref() && list.iter().any(|b| &b.name == name)
            });
            let branches = list.into_iter().map(|b| b.name).collect();
            let mut upstream = None;
            let mut upstream_remote = None;
            let mut stopped = None;
            let (ahead, behind, mut unstaged_files, mut staged_files, untracked_dirs) =
                match resolve_work_dir(&repo, viewed.as_deref(), &worktrees) {
                    Some(dir) => {
                        let shown = viewed.as_deref().or(branch.as_deref());
                        let found = shown.and_then(|b| crate::remote::upstream_of(&dir, b));
                        upstream_remote = found.as_ref().map(|(_, remote)| remote.clone());
                        upstream = found.map(|(name, _)| name);
                        stopped = crate::remote::stopped(&dir);
                        // Against the upstream only. Without one there is
                        // nothing to count against (the pane offers to
                        // publish), and termide's guesses cost up to four
                        // more commands.
                        let (ahead, behind) = if upstream.is_some() {
                            git::get_ahead_behind(&dir)
                        } else {
                            (0, 0)
                        };
                        let unstaged = git::get_unstaged_files(&dir);
                        let staged = git::get_staged_files(&dir);
                        // Only asked when there are new files to fold.
                        let dirs = if unstaged.iter().any(|f| f.untracked) {
                            crate::ops::untracked_dirs(&dir)
                        } else {
                            HashSet::new()
                        };
                        (ahead, behind, unstaged, staged, dirs)
                    }
                    None => {
                        let name = viewed.as_deref().unwrap_or("HEAD");
                        let (ahead, behind) = git::get_ahead_behind_of(&repo, name);
                        (ahead, behind, Vec::new(), Vec::new(), HashSet::new())
                    }
                };
            let stash_count = git::stash_list(&repo).len();
            // Only asked when needed: a branch with an upstream has a remote,
            // and the list is for choosing where to publish.
            let remotes = match upstream_remote {
                Some(remote) => vec![remote],
                None => crate::remote::remotes(&repo),
            };
            unstaged_files.sort_by(|a, b| a.path.cmp(&b.path));
            staged_files.sort_by(|a, b| a.path.cmp(&b.path));
            let _ = tx.send(GitStatusRefreshResult {
                requested,
                branch,
                branches,
                viewed,
                worktrees,
                ahead,
                behind,
                unstaged_files,
                staged_files,
                untracked_dirs,
                stash_count,
                upstream,
                remotes,
                stopped,
            });
        });
    }

    /// Apply an async refresh result if one is ready. Returns `true`
    /// when the panel state changed so the caller can emit
    /// `NeedsRedraw`.
    pub(crate) fn poll_refresh(&mut self) -> bool {
        let Some(rx) = self.refresh_rx.as_ref() else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.refresh_rx = None;
                self.refresh_outdated = false;
                self.is_loading = false;
                self.run_pending_refresh();
                return true;
            }
        };
        self.refresh_rx = None;

        if std::mem::take(&mut self.refresh_outdated) {
            self.start_refresh(self.is_loading);
            return false;
        }

        // The view changed while the worker ran: its snapshot shows another
        // working copy.
        if result.requested != self.viewed {
            self.refresh_pending = false;
            let loud = std::mem::take(&mut self.refresh_pending_loud) || self.is_loading;
            self.start_refresh(loud);
            return false;
        }

        let held = self
            .get_visible_buttons()
            .get(self.selected_button)
            .copied();
        self.branch = result.branch;
        self.branches = result.branches;
        self.viewed = result.viewed;
        self.worktrees = result.worktrees;
        self.ahead = result.ahead;
        self.behind = result.behind;
        self.unstaged_files = result.unstaged_files;
        self.staged_files = result.staged_files;
        self.untracked_dirs = result.untracked_dirs;
        self.stash_count = result.stash_count;
        self.upstream = result.upstream;
        self.remotes = result.remotes;
        self.stopped = result.stopped;

        self.rebuild_trees();
        self.keep_button(held);

        // Adjust cursor to stay within bounds (cursor is virtual line)
        let max_cursor = self.total_virtual_lines().saturating_sub(1);
        if self.cursor > max_cursor {
            self.cursor = max_cursor;
        }
        if !self.is_selectable_line(self.cursor) {
            self.cursor = self.find_nearest_selectable_line(self.cursor);
        }

        self.is_loading = false;
        // Without a pass queued, none was asked for since this one started:
        // what the panel missed while stale is in.
        if !self.refresh_pending {
            self.is_stale = false;
        }
        self.run_pending_refresh();
        true
    }

    /// If a refresh was requested while a worker was in flight, run the single
    /// coalesced follow-up pass now that the receiver is free, quiet unless a
    /// visible refresh asked for it.
    pub(crate) fn run_pending_refresh(&mut self) {
        if self.refresh_pending {
            self.refresh_pending = false;
            let loud = std::mem::take(&mut self.refresh_pending_loud);
            self.start_refresh(loud);
        }
    }

    /// Sort the files into the lists: conflicts, staged, the rest, and new
    /// files where the setting puts them.
    fn sort_into_lists(&self) -> [Vec<Entry>; 4] {
        let mut lists: [Vec<Entry>; 4] = Default::default();
        let mut conflicted: Vec<PathBuf> = self
            .unstaged_files
            .iter()
            .map(|f| (&f.path, f.status))
            .chain(self.staged_files.iter().map(|f| (&f.path, f.status)))
            .filter(|(_, status)| *status == 'U')
            .map(|(path, _)| path.clone())
            .collect();
        conflicted.sort();
        conflicted.dedup();
        // Git lists a conflicted file once more, as changed: it belongs to
        // the conflicts alone.
        let in_conflict: HashSet<&PathBuf> = conflicted.iter().collect();
        let others_staged: Vec<Entry> = self
            .staged_files
            .iter()
            .filter(|f| !in_conflict.contains(&f.path))
            .map(|f| Entry {
                path: f.path.clone(),
                status: f.status,
                untracked: false,
            })
            .collect();
        let others_unstaged: Vec<&UnstagedFile> = self
            .unstaged_files
            .iter()
            .filter(|f| !in_conflict.contains(&f.path))
            .collect();
        lists[GroupKind::Merge.index()] = conflicted
            .clone()
            .into_iter()
            .map(|path| Entry {
                path,
                status: 'U',
                untracked: false,
            })
            .collect();
        lists[GroupKind::Staged.index()] = others_staged;
        for f in others_unstaged {
            let kind = match (f.untracked, self.untracked_mode) {
                (false, _) | (true, UntrackedMode::Mixed) => GroupKind::Changes,
                (true, UntrackedMode::Separate) => GroupKind::Untracked,
                (true, UntrackedMode::Hidden) => continue,
            };
            lists[kind.index()].push(Entry {
                path: f.path.clone(),
                status: f.status,
                untracked: f.untracked,
            });
        }
        lists
    }

    /// Rebuild the lists and their trees from the files of the last refresh.
    ///
    /// Everything derived from a node list — visible rows, tree prefixes,
    /// folder counts and the aggregate status that colours folder rows —
    /// comes from `recompute_visible`, the one place that knows the full set,
    /// so a refresh and a fold/unfold cannot drift apart again.
    pub(crate) fn rebuild_trees(&mut self) {
        let lists = self.sort_into_lists();
        for (kind, files) in GroupKind::ALL.into_iter().zip(lists) {
            let group = &mut self.groups[kind.index()];
            group.tree.closed_by_default = self.untracked_dirs.clone();
            let entries: Vec<tree::FileEntry> = files
                .iter()
                .enumerate()
                .map(|(index, f)| tree::FileEntry {
                    path: f.path.clone(),
                    index,
                    status: f.status,
                    untracked: f.untracked,
                })
                .collect();
            let ft = &group.tree;
            group.tree.tree = if self.flat {
                tree::build_flat(&entries, &self.untracked_dirs, |dir| ft.is_open(dir))
            } else {
                tree::build_tree(&entries, |dir| ft.is_open(dir))
            };
            group.files = files;
            group.tree.recompute_visible();
        }
        // A marked file that is gone, or moved to another list, is unmarked.
        let groups = &self.groups;
        self.marked
            .retain(|(kind, path)| groups[kind.index()].files.iter().any(|f| &f.path == path));
        self.recompute_rows();
    }

    /// The rows of the files area: each list shown, with its header. Changes
    /// is always shown, the other lists only when they hold something.
    pub(crate) fn recompute_rows(&mut self) {
        self.rows.clear();
        for kind in GroupKind::ALL {
            let group = &self.groups[kind.index()];
            if kind != GroupKind::Changes && group.files.is_empty() {
                continue;
            }
            self.rows.push(Row::Header(kind));
            self.rows
                .extend((0..group.tree.visible.len()).map(|i| Row::Node(kind, i)));
        }
    }

    /// Toggle expand/collapse for a directory node.
    pub(crate) fn toggle_dir_expand(&mut self, kind: GroupKind, tree_idx: usize) {
        let section = &mut self.groups[kind.index()].tree;
        if let tree::TreeNodeKind::Directory { expanded } = section.tree[tree_idx].kind {
            let path = section.tree[tree_idx].full_path.clone();
            section.set_open(&path, !expanded);
            section.tree[tree_idx].kind = tree::TreeNodeKind::Directory {
                expanded: !expanded,
            };
        }
        section.recompute_visible();
        self.recompute_rows();

        // Clamp cursor
        let max_cursor = self.total_virtual_lines().saturating_sub(1);
        if self.cursor > max_cursor {
            self.cursor = max_cursor;
        }
    }

    /// Fold every folder of every list when any is open, otherwise open
    /// them all. The cursor keeps its row, or goes to the folder above it
    /// that now holds it.
    pub(crate) fn toggle_all_folds(&mut self) {
        let open = !self.groups.iter().any(|g| g.tree.any_open());
        let at = self.cursor_anchor();
        for group in &mut self.groups {
            group.tree.set_all_open(open);
        }
        self.recompute_rows();
        if let Some(at) = at {
            self.cursor = self.row_of(at);
        }
        let max_cursor = self.total_virtual_lines().saturating_sub(1);
        self.cursor = self.cursor.min(max_cursor);
        self.ensure_cursor_visible();
    }

    /// Switch between the tree and a flat list of files. The cursor keeps
    /// its file.
    pub fn toggle_flat(&mut self) {
        let at = self.cursor_anchor();
        self.flat = !self.flat;
        self.rebuild_trees();
        if let Some(at) = at {
            self.cursor = self.row_of(at);
        }
        let max_cursor = self.total_virtual_lines().saturating_sub(1);
        self.cursor = self.cursor.min(max_cursor);
        self.ensure_cursor_visible();
    }

    /// Where new files are listed. Takes effect at once.
    pub fn set_untracked_mode(&mut self, mode: UntrackedMode) {
        if self.untracked_mode != mode {
            let at = self.cursor_anchor();
            self.untracked_mode = mode;
            self.rebuild_trees();
            if let Some(at) = at {
                self.cursor = self.row_of(at);
            }
            let max_cursor = self.total_virtual_lines().saturating_sub(1);
            self.cursor = self.cursor.min(max_cursor);
        }
    }

    /// What the cursor is on: a list's header (`None` path) or a row of it.
    fn cursor_anchor(&self) -> Option<(GroupKind, Option<PathBuf>)> {
        Some(match self.get_selection()? {
            Selection::Header(kind) => (kind, None),
            Selection::Dir(kind, i) => (
                kind,
                Some(self.groups[kind.index()].tree.tree[i].full_path.clone()),
            ),
            Selection::File(kind, i) => (
                kind,
                Some(self.groups[kind.index()].files.get(i)?.path.clone()),
            ),
        })
    }

    /// The row showing `path` in its list, or the nearest folder above it
    /// that is shown; the list's header for no path, or the first row.
    fn row_of(&self, (kind, path): (GroupKind, Option<PathBuf>)) -> usize {
        let Some(header) = self.rows.iter().position(|row| *row == Row::Header(kind)) else {
            return 0;
        };
        let Some(path) = path else {
            return header;
        };
        let section = &self.groups[kind.index()].tree;
        section
            .visible
            .iter()
            .enumerate()
            .filter(|&(_, &node)| path.starts_with(&section.tree[node].full_path))
            .max_by_key(|&(_, &node)| section.tree[node].depth)
            .map_or(header, |(row, _)| header + 1 + row)
    }
}
