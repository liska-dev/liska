//! Watching a repository for changes: a tool's `on_tick` asks
//! [`RepoWatch::poll`] whether anything moved since the last tick.
//!
//! The work is termide's `UnifiedWatcher`: OS notifications for the working
//! tree (ignored directories left out) and for the index, `HEAD` and refs.
//! It runs no program, walks the tree on a thread of its own and installs
//! its watches a few per tick, so nothing here blocks the event loop. When
//! the OS watcher cannot be had, [`RepoWatch::poll`] answers "changed" every
//! [`FALLBACK_EVERY`] instead.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use termide_watcher::{UnifiedWatcher, WatchEvent};

/// How often a repository is taken as changed when it cannot be watched.
pub const FALLBACK_EVERY: Duration = Duration::from_secs(2);

pub struct RepoWatch {
    watcher: Option<UnifiedWatcher>,
    root: Option<PathBuf>,
    /// Whether `root` is watched by the OS watcher.
    watched: bool,
    last_fallback: Instant,
}

impl Default for RepoWatch {
    fn default() -> Self {
        Self::new()
    }
}

impl RepoWatch {
    pub fn new() -> Self {
        Self {
            watcher: UnifiedWatcher::new().ok(),
            root: None,
            watched: false,
            last_fallback: Instant::now(),
        }
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Watch `root` (a working copy's top directory) instead of what was
    /// watched before; `None` watches nothing.
    pub fn set_root(&mut self, root: Option<PathBuf>) {
        if self.root == root {
            return;
        }
        if let (Some(watcher), Some(old), true) =
            (self.watcher.as_mut(), self.root.as_ref(), self.watched)
        {
            watcher.unwatch_repository(old);
        }
        self.watched = match (self.watcher.as_mut(), root.as_ref()) {
            (Some(watcher), Some(new)) => watcher.watch_repository(new.clone()).is_ok(),
            _ => false,
        };
        self.root = root;
        self.last_fallback = Instant::now();
    }

    /// Whether the watched repository changed since the last call. Cheap:
    /// meant to be called on every tick.
    pub fn poll(&mut self) -> bool {
        let Some(root) = self.root.as_ref() else {
            return false;
        };
        let Some(watcher) = self.watcher.as_mut().filter(|_| self.watched) else {
            if self.last_fallback.elapsed() < FALLBACK_EVERY {
                return false;
            }
            self.last_fallback = Instant::now();
            return true;
        };
        watcher.poll_pending();
        let mut changed = false;
        for event in watcher.poll_events() {
            match event {
                WatchEvent::GitignoreChanged(repo) => {
                    watcher.reload_repo_ignores(&repo);
                    changed = true;
                }
                WatchEvent::GitCommit(_) => changed = true,
                WatchEvent::DirectoryChanged { changed: path, .. } => {
                    changed |= path.starts_with(root);
                }
                WatchEvent::FileChanged(_) | WatchEvent::Rescan => changed = true,
            }
        }
        changed
    }
}
