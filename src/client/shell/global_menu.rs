use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClientGlobalMenuAction {
    Binding(crate::input::KeybindAction),
    /// Agents by the place they are in, or the most urgent first.
    AgentSort,
}

pub(super) fn global_menu_attention(snapshot: &ClientShellSnapshot) -> bool {
    snapshot.integration_updates_available
}

pub(super) fn global_menu_item_has_badge(
    snapshot: &ClientShellSnapshot,
    action: ClientGlobalMenuAction,
) -> bool {
    action == ClientGlobalMenuAction::Binding(crate::input::KeybindAction::Settings)
        && snapshot.integration_updates_available
}

pub(super) fn global_menu_items(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
) -> Vec<(&'static str, ClientGlobalMenuAction)> {
    let mut items = vec![
        (
            "settings",
            ClientGlobalMenuAction::Binding(crate::input::KeybindAction::Settings),
        ),
        (
            "keybinds",
            ClientGlobalMenuAction::Binding(crate::input::KeybindAction::Help),
        ),
        (
            "reload config",
            ClientGlobalMenuAction::Binding(crate::input::KeybindAction::ReloadConfig),
        ),
    ];
    // A view set by a program brings an order of its own.
    if snapshot.agent_view_label.is_none() {
        items.push((
            match sort {
                crate::config::AgentPanelSortConfig::Spaces => "sort agents by urgency",
                crate::config::AgentPanelSortConfig::Priority => "sort agents by place",
            },
            ClientGlobalMenuAction::AgentSort,
        ));
    }
    items.push((
        "detach",
        ClientGlobalMenuAction::Binding(crate::input::KeybindAction::Detach),
    ));
    items
}

impl ClientShellState {
    pub(super) fn toggle_global_menu(&mut self) {
        if matches!(self.overlay, Some(ClientShellOverlay::GlobalMenu(_))) {
            self.overlay = None;
        } else {
            self.overlay = Some(ClientShellOverlay::GlobalMenu(ClientGlobalMenuOverlay {
                highlighted: 0,
            }));
        }
    }

    /// Kept as a preference of this client.
    pub(super) fn toggle_agent_sort(&mut self, outcome: &mut ClientShellInput) {
        use crate::config::AgentPanelSortConfig;
        self.config.agent_panel_sort = match self.config.agent_panel_sort {
            AgentPanelSortConfig::Spaces => AgentPanelSortConfig::Priority,
            AgentPanelSortConfig::Priority => AgentPanelSortConfig::Spaces,
        };
        self.agent_panel_sort_manual = true;
        self.agent_scroll = 0;
        self.persist_chrome_preferences(outcome);
        outcome.repaint = true;
    }

    pub(super) fn move_global_menu_selection(&mut self, delta: isize) {
        let item_count = self.snapshot.as_deref().map_or(0, |snapshot| {
            global_menu_items(snapshot, self.config.agent_panel_sort).len()
        });
        let Some(ClientShellOverlay::GlobalMenu(menu)) = self.overlay.as_mut() else {
            return;
        };
        menu.highlighted = (menu.highlighted as isize + delta)
            .clamp(0, item_count.saturating_sub(1) as isize) as usize;
    }

    pub(super) fn activate_global_menu_item(
        &mut self,
        index: usize,
        outcome: &mut ClientShellInput,
    ) {
        let Some(action) = self.snapshot.as_deref().and_then(|snapshot| {
            global_menu_items(snapshot, self.config.agent_panel_sort)
                .get(index)
                .map(|(_, action)| *action)
        }) else {
            return;
        };
        self.overlay = None;
        match action {
            ClientGlobalMenuAction::Binding(binding) => {
                self.record_binding(crate::input::KeybindMatch::Action(binding), outcome)
            }
            ClientGlobalMenuAction::AgentSort => self.toggle_agent_sort(outcome),
        }
        outcome.repaint = true;
    }
}
