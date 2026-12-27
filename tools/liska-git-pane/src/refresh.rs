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

/// Status reads under way in the program, and how many may run their git
/// commands side by side. Side by side a read is three times as fast on
/// Windows; but many reads at once (several panes, or the tests) would start
/// hundreds of processes together, and starting processes from many threads
/// at once is slow: a crowd of reads takes its commands in turn instead.
static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const SIDE_BY_SIDE_READS: usize = 2;

/// A status read under way, counted in [`READS`] until dropped.
struct Reading(usize);

impl Reading {
    fn start() -> Self {
        Reading(READS.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1)
    }

    fn side_by_side(&self) -> bool {
        self.0 <= SIDE_BY_SIDE_READS
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READS.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// A git command of a read: on a thread of its own, or done at once.
enum Job<'scope, T> {
    Running(std::thread::ScopedJoinHandle<'scope, T>),
    Done(T),
}

impl<T> Job<'_, T> {
    fn join(self) -> Option<T> {
        match self {
            Job::Running(handle) => handle.join().ok(),
            Job::Done(value) => Some(value),
        }
    }
}

/// Run `command` beside the others when `side_by_side`, else now.
fn job<'scope, T: Send + 'scope>(
    s: &'scope std::thread::Scope<'scope, '_>,
    side_by_side: bool,
    command: impl FnOnce() -> T + Send + 'scope,
) -> Job<'scope, T> {
    if side_by_side {
        Job::Running(s.spawn(command))
    } else {
        Job::Done(command())
    }
}

/// What a status read learns of one working copy.
struct WorkDirStatus {
    upstream: Option<String>,
    remotes: Vec<String>,
    stopped: Option<crate::remote::Stopped>,
    ahead: usize,
    behind: usize,
    unstaged: Vec<git::UnstagedFile>,
    staged: Vec<git::StagedFile>,
    untracked_dirs: HashSet<PathBuf>,
}

/// Read the status of `repo`, showing branch `requested`'s working copy, or
/// the repository's own.
///
/// On Windows every git command costs some 50 ms whatever it does, and a
/// status read runs a dozen: one after another they took 0.6 s with 200
/// changed files. The commands that do not need one another's answers run
/// side by side while the read is (nearly) alone, see [`READS`]. The current
/// branch goes first, alone: every command first reads which programs the
/// repository's settings name (`hardened_git` keeps that for 2 s), and run
/// side by side they would each read it again.
pub(crate) fn read_status(repo: &Path, requested: Option<String>) -> GitStatusRefreshResult {
    let reading = Reading::start();
    let side = reading.side_by_side();
    let branch = git::get_current_branch(repo);
    std::thread::scope(|s| {
        let list = job(s, side, || git::get_branch_list(repo));
        let stash = job(s, side, || git::stash_list(repo).len());
        // The repository's own working copy is known now; another branch's
        // only from the branch list.
        let own = requested.is_none().then(|| {
            let shown = branch.clone();
            job(s, side, move || {
                read_work_dir(repo, repo, shown.as_deref(), side)
            })
        });
        let list = list.join().unwrap_or_default();
        let worktrees = git::linked_worktrees(repo, &list);
        let viewed = requested
            .clone()
            .filter(|name| Some(name) != branch.as_ref() && list.iter().any(|b| &b.name == name));
        let branches = list.into_iter().map(|b| b.name).collect();
        let work = match own {
            Some(own) => own.join(),
            None => resolve_work_dir(repo, viewed.as_deref(), &worktrees).map(|dir| {
                read_work_dir(repo, &dir, viewed.as_deref().or(branch.as_deref()), side)
            }),
        };
        let work = work.unwrap_or_else(|| {
            // A branch checked out nowhere: how far it is from HEAD, no files.
            let name = viewed.as_deref().unwrap_or("HEAD");
            let (ahead, behind) = git::get_ahead_behind_of(repo, name);
            WorkDirStatus {
                upstream: None,
                remotes: crate::remote::remotes(repo),
                stopped: None,
                ahead,
                behind,
                unstaged: Vec::new(),
                staged: Vec::new(),
                untracked_dirs: HashSet::new(),
            }
        });
        let stash_count = stash.join().unwrap_or_default();
        let WorkDirStatus {
            upstream,
            remotes,
            stopped,
            ahead,
            behind,
            mut unstaged,
            mut staged,
            untracked_dirs,
        } = work;
        unstaged.sort_by(|a, b| a.path.cmp(&b.path));
        staged.sort_by(|a, b| a.path.cmp(&b.path));
        GitStatusRefreshResult {
            requested,
            branch,
            branches,
            viewed,
            worktrees,
            ahead,
            behind,
            unstaged_files: unstaged,
            staged_files: staged,
            untracked_dirs,
            stash_count,
            upstream,
            remotes,
            stopped,
        }
    })
}

/// The status of the working copy `dir` of `repo`, on branch `shown`, its
/// git commands side by side when `side`.
fn read_work_dir(repo: &Path, dir: &Path, shown: Option<&str>, side: bool) -> WorkDirStatus {
    std::thread::scope(|s| {
        let remote = job(s, side, || {
            let found = shown.and_then(|branch| crate::remote::upstream_of(dir, branch));
            match found {
                // Against the upstream only. Without one there is nothing to
                // count against (the pane offers to publish), and termide's
                // guesses cost up to four more commands. A branch with an
                // upstream has a remote; the list of them is for choosing
                // where to publish.
                Some((upstream, remote)) => {
                    let (ahead, behind) = git::get_ahead_behind(dir);
                    (Some(upstream), vec![remote], ahead, behind)
                }
                None => (None, crate::remote::remotes(repo), 0, 0),
            }
        });
        let changed = job(s, side, || crate::ops::changed_files(dir));
        let new = job(s, side, || crate::ops::new_files(dir));
        let staged = job(s, side, || git::get_staged_files(dir));
        // Side by side, asked beside the others and kept only when there are
        // new files to fold; in turn, asked only then.
        let folders = side.then(|| s.spawn(|| crate::ops::untracked_dirs(dir)));
        let stopped = crate::remote::stopped(dir);
        let (upstream, remotes, ahead, behind) = remote.join().unwrap_or((None, Vec::new(), 0, 0));
        let mut unstaged = changed.join().unwrap_or_default();
        unstaged.extend(new.join().unwrap_or_default());
        let untracked_dirs = if !unstaged.iter().any(|f| f.untracked) {
            HashSet::new()
        } else if let Some(folders) = folders {
            folders.join().unwrap_or_default()
        } else {
            crate::ops::untracked_dirs(dir)
        };
        WorkDirStatus {
            upstream,
            remotes,
            stopped,
            ahead,
            behind,
            unstaged,
            staged: staged.join().unwrap_or_default(),
            untracked_dirs,
        }
    })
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
            let _ = tx.send(read_status(&repo, requested));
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

/// How long a status read takes, call by call, in a repository with 200
/// changed files: `cargo test -p liska-git-pane time_the_status_read --
/// --ignored --nocapture`, best as a Windows program, where each git command
/// costs most.
#[cfg(test)]
mod timing {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use termide_git as git;

    fn run(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    #[ignore = "a measurement, not a test"]
    fn time_the_status_read() {
        let top = tempfile::tempdir().expect("temp dir");
        let bare = top.path().join("remote.git");
        let repo = top.path().join("repo");
        run(
            top.path(),
            &["init", "-q", "--bare", "-b", "main", "remote.git"],
        );
        run(top.path(), &["init", "-q", "-b", "main", "repo"]);
        for i in 0..200 {
            std::fs::write(repo.join(format!("file{i:03}.txt")), "one\n").expect("write");
        }
        run(&repo, &["add", "."]);
        run(&repo, &["commit", "-q", "-m", "first"]);
        run(
            &repo,
            &["remote", "add", "origin", bare.to_str().expect("utf-8")],
        );
        run(&repo, &["push", "-q", "-u", "origin", "main"]);
        for i in 0..200 {
            std::fs::write(repo.join(format!("file{i:03}.txt")), "two\n").expect("write");
        }
        for i in 0..20 {
            std::fs::write(repo.join(format!("new{i:02}.txt")), "new\n").expect("write");
        }
        let times = std::cell::RefCell::new(BTreeMap::<&str, Vec<Duration>>::new());
        let time = |name: &'static str, f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            times
                .borrow_mut()
                .entry(name)
                .or_default()
                .push(t.elapsed());
        };
        for _ in 0..5 {
            // Each round as a status read starts: after the 2 s the program
            // keys of the repository are cached for.
            std::thread::sleep(Duration::from_millis(2100));
            let total = Instant::now();
            let mut branch = None;
            time("a current_branch", &mut || {
                branch = git::get_current_branch(&repo)
            });
            let mut list = Vec::new();
            time("b branch_list", &mut || list = git::get_branch_list(&repo));
            time("c linked_worktrees", &mut || {
                git::linked_worktrees(&repo, &list);
            });
            time("d upstream_of", &mut || {
                crate::remote::upstream_of(&repo, branch.as_deref().unwrap_or("main"));
            });
            time("e stopped", &mut || {
                crate::remote::stopped(&repo);
            });
            time("f ahead_behind", &mut || {
                git::get_ahead_behind(&repo);
            });
            time("g unstaged_files", &mut || {
                git::get_unstaged_files(&repo);
            });
            time("h staged_files", &mut || {
                git::get_staged_files(&repo);
            });
            time("i untracked_dirs", &mut || {
                crate::ops::untracked_dirs(&repo);
            });
            time("j stash_list", &mut || {
                git::stash_list(&repo);
            });
            times
                .borrow_mut()
                .entry("z total")
                .or_default()
                .push(total.elapsed());
            let whole = Instant::now();
            let read = super::read_status(&repo, None);
            assert_eq!(read.unstaged_files.len(), 220);
            times
                .borrow_mut()
                .entry("zz read_status")
                .or_default()
                .push(whole.elapsed());
        }
        for (name, mut all) in times.into_inner() {
            all.sort();
            println!(
                "{name:20} median {:>6.1} ms",
                all[all.len() / 2].as_secs_f64() * 1000.0
            );
        }
    }
}

/// Many status reads at once take their git commands in turn and stay quick:
/// `cargo test -p liska-git-pane many_reads_at_once -- --ignored --nocapture`.
#[cfg(test)]
mod crowd {
    use std::process::Command;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "a measurement, not a test"]
    fn many_reads_at_once() {
        let handles: Vec<_> = (0..64)
            .map(|_| {
                std::thread::spawn(|| {
                    let dir = tempfile::tempdir().expect("temp dir");
                    let repo = dir.path().to_path_buf();
                    let git = |args: &[&str]| {
                        Command::new("git")
                            .args(args)
                            .current_dir(&repo)
                            .env("GIT_AUTHOR_NAME", "t")
                            .env("GIT_AUTHOR_EMAIL", "t@t")
                            .env("GIT_COMMITTER_NAME", "t")
                            .env("GIT_COMMITTER_EMAIL", "t@t")
                            .output()
                            .expect("git runs")
                    };
                    git(&["init", "-q", "-b", "main"]);
                    std::fs::write(repo.join("a.txt"), "x\n").expect("write");
                    git(&["add", "."]);
                    git(&["commit", "-qm", "x"]);
                    let mut worst = Duration::ZERO;
                    for _ in 0..3 {
                        let t = Instant::now();
                        let read = super::read_status(&repo, None);
                        assert_eq!(read.branch.as_deref(), Some("main"));
                        worst = worst.max(t.elapsed());
                    }
                    worst
                })
            })
            .collect();
        let mut all: Vec<Duration> = handles
            .into_iter()
            .map(|h| h.join().expect("a read"))
            .collect();
        all.sort();
        println!("slowest {:?}, median {:?}", all[63], all[32]);
    }
}
