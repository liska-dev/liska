//! A filterable list overlay, used by the shell profile picker (SPEC 6.1) and
//! the command palette (SPEC 6.5).
//!
//! Typing filters, Up/Down (or Ctrl+P/Ctrl+N, Tab/Shift+Tab) move, Enter runs
//! the selected row and Esc closes. With the mouse: hover selects, a click
//! runs the row, the wheel moves, a click outside closes. A disabled row (a
//! profile whose program is missing) is greyed out and cannot be run.

use super::*;

/// Where a profile picked in the picker is launched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ClientProfileTarget {
    /// Split a pane. `None` ids mean the endpoint's focused workspace/pane.
    SplitPane {
        workspace_id: Option<String>,
        pane_id: Option<String>,
        direction: crate::api::schema::SplitDirection,
    },
    /// Open a new tab in a workspace (`None`: the focused one).
    NewTab { workspace_id: Option<String> },
}

/// What running a picker row does.
#[derive(Debug, Clone)]
pub(super) enum ClientPickerAction {
    /// Run a Liska action or custom command, exactly as its key binding would.
    Binding(crate::input::KeybindMatch),
    /// Run a palette entry registered in `palette_entries.rs`.
    Run(super::palette_entries::PaletteRun),
    /// Launch the named shell profile at the picker's target.
    Profile(String),
}

#[derive(Debug, Clone)]
pub(super) struct ClientPickerItem {
    pub(super) label: String,
    /// Right-aligned note: a key binding, a command line or "not found".
    pub(super) detail: String,
    pub(super) enabled: bool,
    pub(super) action: ClientPickerAction,
}

impl ClientPickerItem {
    fn matches(&self, query: &str) -> bool {
        let haystack = format!("{} {}", self.label, self.detail).to_lowercase();
        query
            .split_whitespace()
            .all(|term| haystack.contains(&term.to_lowercase()))
    }
}

#[derive(Debug)]
pub(super) struct ClientPickerOverlay {
    pub(super) title: &'static str,
    pub(super) placeholder: &'static str,
    /// Set for the profile picker; `None` for the command palette.
    pub(super) profile_target: Option<ClientProfileTarget>,
    pub(super) items: Vec<ClientPickerItem>,
    /// Index into `items`.
    pub(super) selected: usize,
    pub(super) query: TextEditor,
}

impl ClientPickerOverlay {
    pub(super) fn filtered_indices(&self) -> Vec<usize> {
        let query = self.query.as_str().trim();
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| item.matches(query).then_some(index))
            .collect()
    }

    /// The selected row if it is still visible, else the first visible row.
    pub(super) fn selected_index(&self) -> Option<usize> {
        let filtered = self.filtered_indices();
        filtered
            .contains(&self.selected)
            .then_some(self.selected)
            .or_else(|| filtered.first().copied())
    }

    fn move_selection(&mut self, delta: isize) {
        let filtered = self.filtered_indices();
        if filtered.is_empty() {
            return;
        }
        let current = filtered
            .iter()
            .position(|index| *index == self.selected)
            .unwrap_or(0);
        let next = (current as isize + delta).clamp(0, filtered.len() as isize - 1) as usize;
        self.selected = filtered[next];
    }

    fn select_first_match(&mut self) {
        if let Some(first) = self.filtered_indices().first() {
            self.selected = *first;
        }
    }
}

/// Rows for the profile picker from a `profile.list` result.
pub(super) fn profile_picker_items(
    profiles: &[crate::api::schema::ProfileInfo],
) -> Vec<ClientPickerItem> {
    profiles
        .iter()
        .map(|profile| ClientPickerItem {
            label: if profile.is_default {
                format!("{} (default)", profile.name)
            } else {
                profile.name.clone()
            },
            detail: if profile.available {
                std::iter::once(profile.command.as_str())
                    .chain(profile.args.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                "not found".to_owned()
            },
            enabled: profile.available,
            action: ClientPickerAction::Profile(profile.name.clone()),
        })
        .collect()
}

impl ClientShellState {
    /// Handles the three actions this module owns. Returns false for others.
    pub(super) fn handle_picker_action(
        &mut self,
        action: crate::input::KeybindAction,
        outcome: &mut ClientShellInput,
    ) -> bool {
        use crate::input::KeybindAction;
        match action {
            KeybindAction::CommandPalette => self.open_command_palette(),
            KeybindAction::NewPaneWithProfile => self.begin_profile_picker(
                ClientProfileTarget::SplitPane {
                    workspace_id: None,
                    pane_id: None,
                    direction: crate::api::schema::SplitDirection::Right,
                },
                outcome,
            ),
            KeybindAction::NewTabWithProfile => self
                .begin_profile_picker(ClientProfileTarget::NewTab { workspace_id: None }, outcome),
            _ => return false,
        }
        outcome.repaint = true;
        true
    }

    pub(super) fn open_command_palette(&mut self) {
        let items = super::palette_entries::palette_entries(self)
            .into_iter()
            .map(|entry| ClientPickerItem {
                label: entry.label,
                detail: entry.binding,
                enabled: true,
                action: entry.action,
            })
            .collect();
        self.overlay = Some(ClientShellOverlay::Picker(ClientPickerOverlay {
            title: "command palette",
            placeholder: "type to filter actions",
            profile_target: None,
            items,
            selected: 0,
            query: TextEditor::default(),
        }));
    }

    /// Asks the endpoint for its profiles; the picker opens on the answer.
    pub(super) fn begin_profile_picker(
        &mut self,
        target: ClientProfileTarget,
        outcome: &mut ClientShellInput,
    ) {
        self.push_endpoint_method_with_kind(
            crate::api::schema::Method::ProfileList(crate::api::schema::EmptyParams::default()),
            PendingEndpointKind::ProfilePicker(target),
            outcome,
        );
    }

    /// Opens the profile picker with the endpoint's answer. Returns whether to
    /// repaint.
    pub(super) fn handle_profile_list_result(
        &mut self,
        target: ClientProfileTarget,
        result: Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
    ) -> bool {
        match result {
            Ok(crate::api::schema::ResponseResult::ProfileList { profiles }) => {
                if profiles.is_empty() {
                    self.set_endpoint_error(
                        "No shell profiles configured. Run `liska profiles detect`.",
                    );
                    return true;
                }
                self.open_profile_picker(target, &profiles);
                true
            }
            Ok(_) => {
                self.set_endpoint_error("endpoint returned an unexpected profile list");
                true
            }
            Err(_) => true,
        }
    }

    pub(super) fn open_profile_picker(
        &mut self,
        target: ClientProfileTarget,
        profiles: &[crate::api::schema::ProfileInfo],
    ) {
        let selected = profiles
            .iter()
            .position(|profile| profile.is_default && profile.available)
            .or_else(|| profiles.iter().position(|profile| profile.available))
            .unwrap_or(0);
        self.overlay = Some(ClientShellOverlay::Picker(ClientPickerOverlay {
            title: match target {
                ClientProfileTarget::SplitPane { .. } => "new pane with profile",
                ClientProfileTarget::NewTab { .. } => "new tab with profile",
            },
            placeholder: "type to filter profiles",
            profile_target: Some(target),
            items: profile_picker_items(profiles),
            selected,
            query: TextEditor::default(),
        }));
    }

    pub(super) fn insert_picker_text(&mut self, text: &str) -> bool {
        let Some(ClientShellOverlay::Picker(picker)) = self.overlay.as_mut() else {
            return false;
        };
        if picker.query.insert(text) {
            picker.select_first_match();
        }
        true
    }

    /// Key handling while the picker is open. Returns false when it is not.
    pub(super) fn route_picker_key(
        &mut self,
        key: &crate::input::TerminalKey,
        outcome: &mut ClientShellInput,
    ) -> bool {
        use crossterm::event::KeyModifiers;

        let Some(ClientShellOverlay::Picker(picker)) = self.overlay.as_mut() else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.overlay = None,
            KeyCode::Enter => {
                self.accept_picker_selection(outcome);
            }
            KeyCode::Up | KeyCode::BackTab => picker.move_selection(-1),
            KeyCode::Down | KeyCode::Tab => picker.move_selection(1),
            KeyCode::Char('p') if ctrl => picker.move_selection(-1),
            KeyCode::Char('n') if ctrl => picker.move_selection(1),
            KeyCode::PageUp => picker.move_selection(-8),
            KeyCode::PageDown => picker.move_selection(8),
            _ => {
                if picker.query.handle_key(key) == Some(true) {
                    picker.select_first_match();
                }
            }
        }
        outcome.repaint = true;
        true
    }

    /// Mouse handling while the picker is open. Returns false when it is not.
    pub(super) fn route_picker_mouse(
        &mut self,
        kind: crossterm::event::MouseEventKind,
        point: (u16, u16),
        outcome: &mut ClientShellInput,
    ) -> bool {
        use crossterm::event::{MouseButton, MouseEventKind};

        let row_hit = self
            .hits
            .picker_rows
            .iter()
            .find(|(rect, _)| super::contains(*rect, point))
            .map(|(_, index)| *index);
        let inside = super::contains(self.hits.picker_popup, point);
        let Some(ClientShellOverlay::Picker(picker)) = self.overlay.as_mut() else {
            return false;
        };
        match kind {
            MouseEventKind::Moved => {
                if let Some(index) = row_hit {
                    if picker.selected != index {
                        picker.selected = index;
                        outcome.repaint = true;
                    }
                }
            }
            MouseEventKind::ScrollUp => {
                picker.move_selection(-1);
                outcome.repaint = true;
            }
            MouseEventKind::ScrollDown => {
                picker.move_selection(1);
                outcome.repaint = true;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(index) = row_hit {
                    picker.selected = index;
                    self.accept_picker_selection(outcome);
                } else if !inside {
                    self.overlay = None;
                }
                outcome.repaint = true;
            }
            _ => {}
        }
        true
    }

    /// Runs the selected row and closes the picker. A disabled row does
    /// nothing and leaves the picker open.
    pub(super) fn accept_picker_selection(&mut self, outcome: &mut ClientShellInput) {
        let Some(ClientShellOverlay::Picker(picker)) = self.overlay.as_ref() else {
            return;
        };
        let Some(item) = picker
            .selected_index()
            .and_then(|index| picker.items.get(index))
        else {
            return;
        };
        if !item.enabled {
            self.set_endpoint_error(format!("{}: program not found", item.label));
            outcome.repaint = true;
            return;
        }
        let action = item.action.clone();
        let target = picker.profile_target.clone();
        self.overlay = None;
        outcome.repaint = true;
        match action {
            ClientPickerAction::Binding(binding) => {
                if let crate::input::KeybindMatch::Action(action) = &binding {
                    self.remember_palette_action(*action);
                }
                self.record_binding(binding, outcome)
            }
            ClientPickerAction::Run(run) => run(self, outcome),
            ClientPickerAction::Profile(name) => {
                if let Some(target) = target {
                    self.launch_profile(name, target, outcome);
                }
            }
        }
    }

    /// The palette lists the actions run from it last first. Risky ones are
    /// left out: they stay at the end, whatever was done before.
    fn remember_palette_action(&mut self, action: crate::input::KeybindAction) {
        const REMEMBERED: usize = 3;
        if super::palette_entries::is_risky(action) {
            return;
        }
        self.palette_recent.retain(|recent| *recent != action);
        self.palette_recent.insert(0, action);
        self.palette_recent.truncate(REMEMBERED);
    }

    fn launch_profile(
        &mut self,
        profile: String,
        target: ClientProfileTarget,
        outcome: &mut ClientShellInput,
    ) {
        use crate::api::schema::{Method, PaneSplitParams, TabCreateParams};

        let snapshot = self.snapshot.as_deref();
        let focused_workspace = snapshot.and_then(|s| s.focused_workspace_id.clone());
        let focused_pane = snapshot.and_then(|s| s.focused_pane_id.clone());
        let method = match target {
            ClientProfileTarget::SplitPane {
                workspace_id,
                pane_id,
                direction,
            } => {
                let pane_given = pane_id.is_some();
                Method::PaneSplit(PaneSplitParams {
                    workspace_id: workspace_id
                        .or_else(|| (!pane_given).then_some(focused_workspace).flatten()),
                    target_pane_id: pane_id.or(focused_pane),
                    direction,
                    ratio: None,
                    cwd: None,
                    focus: true,
                    right_click: Default::default(),
                    env: Default::default(),
                    profile: Some(profile),
                })
            }
            ClientProfileTarget::NewTab { workspace_id } => Method::TabCreate(TabCreateParams {
                workspace_id: workspace_id.or(focused_workspace),
                cwd: None,
                focus: true,
                label: None,
                env: Default::default(),
                profile: Some(profile),
            }),
        };
        self.push_endpoint_method(method, outcome);
    }
}

/// What the picker drew, for hit testing and the text cursor.
pub(super) struct PickerRender {
    pub(super) area: Rect,
    pub(super) rows: Vec<(Rect, usize)>,
    pub(super) cursor: Option<crate::protocol::CursorState>,
}

const PICKER_WIDTH: u16 = 76;
const PICKER_MAX_ROWS: u16 = 16;

pub(super) fn render_picker(
    b: &mut Buffer,
    picker: &ClientPickerOverlay,
    p: &Palette,
) -> Option<PickerRender> {
    let screen = b.area;
    let filtered = picker.filtered_indices();
    let width = PICKER_WIDTH.min(screen.width.saturating_sub(4));
    let body_rows = (picker.items.len() as u16).clamp(1, PICKER_MAX_ROWS);
    let height = (body_rows + 5).min(screen.height.saturating_sub(2));
    if width < 20 || height < 6 {
        return None;
    }
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 3,
        width,
        height,
    );
    let background = Style::default()
        .bg(p.panel_bg)
        .remove_modifier(Modifier::DIM);
    let border = Style::default()
        .fg(p.accent)
        .bg(p.panel_bg)
        .remove_modifier(Modifier::DIM);
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let edge_x = x == area.x || x + 1 == area.right();
            let top = y == area.y;
            let bottom = y + 1 == area.bottom();
            let symbol = match (top, bottom, x == area.x, x + 1 == area.right()) {
                (true, _, true, _) => "┌",
                (true, _, _, true) => "┐",
                (_, true, true, _) => "└",
                (_, true, _, true) => "┘",
                (true, _, _, _) | (_, true, _, _) => "─",
                _ if edge_x => "│",
                _ => " ",
            };
            b[(x, y)]
                .set_symbol(symbol)
                .set_style(if symbol == " " { background } else { border });
        }
    }
    let inner = Rect::new(area.x + 1, area.y + 1, area.width - 2, area.height - 2);
    let text = Style::default().fg(p.text).bg(p.panel_bg);
    let muted = Style::default().fg(p.overlay0).bg(p.panel_bg);

    render::put_text(
        b,
        inner.x,
        inner.y,
        inner.width,
        &format!(" {}", picker.title),
        text.add_modifier(Modifier::BOLD),
    );
    let count = if filtered.len() == picker.items.len() {
        format!("{} ", picker.items.len())
    } else {
        format!("{}/{} ", filtered.len(), picker.items.len())
    };
    render::put_right_text(b, inner, inner.y, &count, muted);

    let search_y = inner.y + 1;
    render::put_text(b, inner.x, search_y, inner.width, " > ", text);
    let search = Rect::new(inner.x + 3, search_y, inner.width.saturating_sub(4), 1);
    let cursor = text_editor::render(b, search, &picker.query, text);
    if picker.query.as_str().is_empty() {
        render::put_text(
            b,
            search.x,
            search.y,
            search.width,
            picker.placeholder,
            muted,
        );
    }
    render::put_text(
        b,
        inner.x,
        inner.y + 2,
        inner.width,
        &"─".repeat(inner.width as usize),
        Style::default().fg(p.surface1).bg(p.panel_bg),
    );

    let body = Rect::new(
        inner.x,
        inner.y + 3,
        inner.width,
        inner.height.saturating_sub(3),
    );
    let visible = body.height.max(1) as usize;
    let selected = picker.selected_index();
    let selected_position = selected
        .and_then(|selected| filtered.iter().position(|index| *index == selected))
        .unwrap_or(0);
    let start = selected_position
        .saturating_sub(visible.saturating_sub(1))
        .min(filtered.len().saturating_sub(visible));
    let mut rows = Vec::new();
    for (line, index) in filtered
        .iter()
        .copied()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let item = &picker.items[index];
        let rect = Rect::new(body.x, body.y + line as u16, body.width, 1);
        let is_selected = Some(index) == selected;
        let (row_style, detail_style) = match (is_selected, item.enabled) {
            (true, true) => {
                let style = Style::default()
                    .fg(p.accent_foreground())
                    .bg(p.accent)
                    .add_modifier(Modifier::BOLD);
                (style, style)
            }
            // A missing program stays grey even under the selection bar.
            (true, false) => {
                let style = Style::default().fg(p.overlay0).bg(p.surface0);
                (style, style)
            }
            (false, true) => (text, muted),
            (false, false) => (muted, Style::default().fg(p.red).bg(p.panel_bg)),
        };
        b.set_style(rect, row_style);
        let detail_width = render::display_width(&item.detail).min(rect.width / 2);
        render::put_text(
            b,
            rect.x,
            rect.y,
            rect.width.saturating_sub(detail_width + 2),
            &format!(" {}", item.label),
            row_style,
        );
        if !item.detail.is_empty() {
            let detail_area = Rect::new(
                rect.right().saturating_sub(detail_width + 1),
                rect.y,
                detail_width,
                1,
            );
            render::put_text(
                b,
                detail_area.x,
                detail_area.y,
                detail_area.width,
                &item.detail,
                detail_style,
            );
        }
        rows.push((rect, index));
    }
    if filtered.is_empty() {
        render::put_text(b, body.x, body.y, body.width, " no matches", muted);
    }
    Some(PickerRender { area, rows, cursor })
}
