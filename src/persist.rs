//! Session persistence — save/restore workspaces, layouts, and working directories.
//!
//! Stored at `~/.config/liska/session.json`.
//! Optional pane screen history is stored separately at `session-history.json`.

mod io;
mod restore;
mod snapshot;
mod writer;

pub use self::io::{clear_history, load, load_history};
pub(crate) use self::restore::restored_worktree_space_membership;
#[cfg(unix)]
#[allow(unused_imports)]
pub use self::restore::{handoff_pane_aliases, restore_handoff, restore_handoff_with_shell_config};
#[allow(unused_imports)]
pub use self::restore::{restore, restore_with_shell_config};
#[cfg(all(test, unix))]
pub(crate) use self::snapshot::PaneSnapshot;
pub use self::snapshot::{
    capture, capture_history, DirectionSnapshot, LayoutSnapshot, SessionHistorySnapshot,
    SessionSnapshot, TabSnapshot, WorkspaceSnapshot,
};
pub(crate) use self::writer::{has_saved_session, session_backups_dir, SessionWriter};
