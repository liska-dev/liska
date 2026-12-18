//! What the command palette lists (SPEC 6.5).
//!
//! The palette is built from three sources, in this order:
//!
//! 1. **The action registry** — `crate::input::action_bindings`, the same
//!    table key resolution uses. Every action in it is listed with its key
//!    binding. Adding a `KeybindAction` only needs a name in [`action_label`]
//!    (the match is exhaustive, so the compiler asks for it).
//! 2. **Custom commands** from `[[keys.command]]`.
//! 3. **Registered entries** — [`registered_palette_entries`] below.
//!
//! # Registering a palette entry from another feature
//!
//! Add one line to [`registered_palette_entries`]:
//!
//! ```ignore
//! PaletteEntry::run("Open files here", open_files_here),
//! ```
//!
//! where the function has the [`PaletteRun`] signature
//! `fn(&mut ClientShellState, &mut ClientShellInput)`. It runs after the
//! palette has closed, with the same access a key binding handler has: read
//! `state.snapshot` for the focused workspace/tab/pane and send API methods
//! with `state.push_endpoint_method(method, outcome)`. An entry that should
//! also have a key binding is better added as a `KeybindAction`, which lists
//! it here automatically.

use super::picker::ClientPickerAction;
use super::*;
use crate::input::{KeybindAction, KeybindMatch};

/// Handler of a registered palette entry.
pub(super) type PaletteRun = fn(&mut ClientShellState, &mut ClientShellInput);

/// One row of the command palette.
#[derive(Debug, Clone)]
pub(super) struct PaletteEntry {
    pub(super) label: String,
    /// Key binding shown on the right; empty when there is none.
    pub(super) binding: String,
    pub(super) action: ClientPickerAction,
}

impl PaletteEntry {
    /// An entry that runs `run` when chosen and has no key binding.
    #[allow(dead_code)] // the registration API; first used by tool commands
    pub(super) fn run(label: impl Into<String>, run: PaletteRun) -> Self {
        Self {
            label: label.into(),
            binding: String::new(),
            action: ClientPickerAction::Run(run),
        }
    }
}

/// Entries other features add to the palette. See the module docs.
pub(super) fn registered_palette_entries(_state: &ClientShellState) -> Vec<PaletteEntry> {
    Vec::new()
}

/// Palette name of an action, or `None` for actions that make no sense in a
/// list (the palette itself and the indexed "switch to number N" actions).
pub(super) fn action_label(action: KeybindAction) -> Option<&'static str> {
    Some(match action {
        KeybindAction::NewWorkspace => "New workspace",
        KeybindAction::NewWorktree => "New worktree",
        KeybindAction::OpenWorktree => "Open worktree…",
        KeybindAction::RemoveWorktree => "Delete worktree checkout…",
        KeybindAction::RenameWorkspace => "Rename workspace",
        KeybindAction::CloseWorkspace => "Close workspace",
        KeybindAction::WorkspacePicker => "Workspace navigation",
        KeybindAction::PreviousWorkspace => "Previous workspace",
        KeybindAction::NextWorkspace => "Next workspace",
        KeybindAction::PreviousAgent => "Previous agent",
        KeybindAction::NextAgent => "Next agent",
        KeybindAction::NewTab => "New tab",
        KeybindAction::NewTabWithProfile => "New tab with profile…",
        KeybindAction::RenameTab => "Rename tab",
        KeybindAction::PreviousTab => "Previous tab",
        KeybindAction::NextTab => "Next tab",
        KeybindAction::MoveTabPrevious => "Move tab left",
        KeybindAction::MoveTabNext => "Move tab right",
        KeybindAction::CloseTab => "Close tab",
        KeybindAction::RenamePane => "Rename pane",
        KeybindAction::FocusPaneLeft => "Focus pane left",
        KeybindAction::FocusPaneDown => "Focus pane down",
        KeybindAction::FocusPaneUp => "Focus pane up",
        KeybindAction::FocusPaneRight => "Focus pane right",
        KeybindAction::SwapPaneLeft => "Swap pane left",
        KeybindAction::SwapPaneDown => "Swap pane down",
        KeybindAction::SwapPaneUp => "Swap pane up",
        KeybindAction::SwapPaneRight => "Swap pane right",
        KeybindAction::SplitVertical => "Split right",
        KeybindAction::SplitHorizontal => "Split down",
        KeybindAction::NewPaneWithProfile => "Split with profile…",
        KeybindAction::ClosePane => "Close pane",
        KeybindAction::EditScrollback => "Edit scrollback",
        KeybindAction::ClearPane => "Clear pane",
        KeybindAction::CopyMode => "Copy mode",
        KeybindAction::Zoom => "Zoom pane",
        KeybindAction::EnterResizeMode => "Resize mode",
        KeybindAction::ResizePaneLeft => "Resize pane left",
        KeybindAction::ResizePaneDown => "Resize pane down",
        KeybindAction::ResizePaneUp => "Resize pane up",
        KeybindAction::ResizePaneRight => "Resize pane right",
        KeybindAction::ToggleSidebar => "Toggle sidebar",
        KeybindAction::CyclePaneNext => "Next pane",
        KeybindAction::CyclePanePrevious => "Previous pane",
        KeybindAction::LastPane => "Last pane",
        KeybindAction::Help => "Key bindings help",
        KeybindAction::Settings => "Settings",
        KeybindAction::ReloadConfig => "Reload config",
        KeybindAction::OpenNotificationTarget => "Open notification target",
        KeybindAction::Detach => "Detach",
        KeybindAction::OpenNavigator => "Session navigator",
        KeybindAction::OpenFiles => "Open files here",
        KeybindAction::OpenGit => "Open git here",
        KeybindAction::CommandPalette
        | KeybindAction::SwitchWorkspace(_)
        | KeybindAction::SwitchTab(_)
        | KeybindAction::FocusAgent(_) => return None,
    })
}

/// Everything the palette lists, in display order.
pub(super) fn palette_entries(state: &ClientShellState) -> Vec<PaletteEntry> {
    let keybinds = &state.config.keybinds.keybinds;
    let mut entries: Vec<PaletteEntry> = crate::input::action_bindings(keybinds)
        .into_iter()
        .filter_map(|(bindings, action)| {
            Some(PaletteEntry {
                label: action_label(action)?.to_owned(),
                binding: bindings.label().unwrap_or_default(),
                action: ClientPickerAction::Binding(KeybindMatch::Action(action)),
            })
        })
        .collect();
    entries.sort_by(|a, b| a.label.cmp(&b.label));
    entries.extend(keybinds.custom_commands.iter().map(|command| {
        PaletteEntry {
            label: command
                .description
                .clone()
                .filter(|description| !description.trim().is_empty())
                .unwrap_or_else(|| format!("Run: {}", command.command)),
            binding: command.bindings.label().unwrap_or_default(),
            action: ClientPickerAction::Binding(KeybindMatch::Command(command.clone())),
        }
    }));
    entries.extend(registered_palette_entries(state));
    entries
}
