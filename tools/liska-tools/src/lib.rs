//! Liska tool panes.
//!
//! Each tool is a termide panel hosted as a standalone full-screen terminal
//! program by the shared [`host`]. See `tools/README.md` for how to add one.

pub mod core_link;
pub mod diff;
pub mod edit;
pub mod files;
pub mod git;
pub mod host;
pub mod theme_config;
pub mod view;
