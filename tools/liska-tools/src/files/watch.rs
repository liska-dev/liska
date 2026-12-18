//! Keeping the listing current: what termide's `app/watcher.rs` does for its
//! panels, for the one file manager of this tool.
//!
//! The panel is asked what it shows (`GetFsWatchInfo`); inside a git
//! repository the whole repository is watched (ignored directories left
//! out), elsewhere only the directory on screen. Changes go back to the
//! panel as `OnFsUpdate` / `OnGitUpdate`. The watcher reads `.gitignore`
//! files and never runs a program.

use std::path::{Path, PathBuf};

use termide_core::{CommandResult, Panel, PanelCommand};
use termide_panel_file_manager::FileManager;
use termide_watcher::{UnifiedWatcher, WatchEvent, WatchTarget};

/// Above this many changed paths in one batch, one path per directory is
/// passed on: the panel tests paths by directory, never by file name.
const BURST: usize = 64;

#[derive(Default)]
pub struct Watch {
    /// Created on first use; `None` again if the OS refuses a watcher.
    watcher: Option<UnifiedWatcher>,
    failed: bool,
    held: Option<WatchTarget>,
    /// The directory the held watch was chosen for.
    seen: Option<PathBuf>,
}

impl Watch {
    /// What the panel needs watched right now.
    fn target(panel: &mut FileManager) -> Option<WatchTarget> {
        if panel.is_remote() {
            // Inside an archive: nothing on disk to follow.
            return None;
        }
        let CommandResult::FsWatchInfo {
            watched_root,
            current_path,
            is_git_repo,
        } = panel.handle_command(PanelCommand::GetFsWatchInfo)
        else {
            return None;
        };
        if let (true, Some(root)) = (is_git_repo, watched_root) {
            return Some(WatchTarget::Repo(root));
        }
        if current_path.as_os_str().is_empty() {
            return None;
        }
        let repo = termide_git::find_repo_root(&current_path);
        let is_git_repo = repo.is_some();
        let root = repo.unwrap_or(current_path);
        panel.handle_command(PanelCommand::SetFsWatchRoot {
            root: Some(root.clone()),
            is_git_repo,
        });
        Some(if is_git_repo {
            WatchTarget::Repo(root)
        } else {
            WatchTarget::Dir(root)
        })
    }

    /// Follow the panel to the directory it shows now.
    fn follow(&mut self, panel: &mut FileManager) {
        let current = panel.get_current_directory();
        let remote = panel.is_remote();
        if !remote && self.seen.as_deref() == Some(current.as_path()) {
            return;
        }
        if remote && self.held.is_none() {
            return;
        }
        self.seen = (!remote).then_some(current);
        let wanted = Self::target(panel);
        if wanted == self.held {
            return;
        }
        if self.watcher.is_none() && !self.failed {
            match UnifiedWatcher::new() {
                Ok(watcher) => self.watcher = Some(watcher),
                Err(_) => self.failed = true,
            }
        }
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        if let Some(old) = self.held.take() {
            watcher.unwatch(&old);
        }
        if let Some(target) = wanted {
            if watcher.watch(&target).is_ok() {
                self.held = Some(target);
            } else {
                // Try again on the next tick.
                self.seen = None;
            }
        }
    }

    /// One tick: follow navigation, then hand what changed to the panel.
    /// `true` when the panel started a reload.
    pub fn tick(&mut self, panel: &mut FileManager) -> bool {
        self.follow(panel);
        let Some(watcher) = self.watcher.as_mut() else {
            return false;
        };
        watcher.poll_pending();
        let events = watcher.poll_events();
        if events.is_empty() {
            return false;
        }
        let mut changed: Vec<PathBuf> = Vec::new();
        let mut repos: Vec<PathBuf> = Vec::new();
        let mut rescan = false;
        for event in events {
            match event {
                WatchEvent::DirectoryChanged { changed: path, .. }
                | WatchEvent::FileChanged(path) => changed.push(path),
                WatchEvent::GitCommit(repo) => repos.push(repo),
                WatchEvent::GitignoreChanged(repo) => {
                    watcher.reload_repo_ignores(&repo);
                    repos.push(repo);
                }
                WatchEvent::Rescan => rescan = true,
            }
        }
        let mut redraw = false;
        if rescan {
            redraw |= panel.handle_command(PanelCommand::Reload).needs_redraw();
        }
        if !repos.is_empty() {
            let paths: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
            redraw |= panel
                .handle_command(PanelCommand::OnGitUpdate { repo_paths: &paths })
                .needs_redraw();
        }
        if changed.len() > BURST {
            let mut dirs = std::collections::HashSet::new();
            changed.retain(|path| dirs.insert(path.parent().map(Path::to_path_buf)));
        }
        let paths: Vec<&Path> = changed.iter().map(PathBuf::as_path).collect();
        termide_panel_file_manager::shared_dir_size_cache().invalidate_ancestors_of_all(&paths);
        for path in paths {
            if panel
                .handle_command(PanelCommand::OnFsUpdate { changed_path: path })
                .needs_redraw()
            {
                redraw = true;
                break;
            }
        }
        redraw
    }
}
