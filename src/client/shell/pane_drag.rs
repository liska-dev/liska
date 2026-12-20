//! Mouse drag-and-drop pane arrangement (SPEC 6.6).
//!
//! A drag starts with the configured modifier plus a left-drag anywhere on a
//! pane, or with a plain left-drag on a pane's title text. While it runs, the
//! pane under the pointer offers zones: an edge docks the dragged pane on that
//! side, the centre swaps the two panes, and a tab in the tab bar moves the
//! pane to that tab. Releasing outside a zone or pressing Esc cancels.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::{
    contains, pane_surface_topology_signature, ClientShellInput, ClientShellMode, ClientShellState,
};
use crate::api::schema::PaneDockSide;
use crate::protocol::FrameData;

/// Share of a pane's width/height, from each edge, that docks instead of swaps.
const EDGE_BAND: f32 = 0.25;

/// What the press landed on; decides what a press without a drag turns into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaneDragHandle {
    /// Modifier held, anywhere on the pane.
    Modifier,
    /// The title text on the pane's top border.
    Title,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaneDragSource {
    pub(super) pane_id: String,
    pub(super) tab_id: String,
    /// Layout the drag was started against; see `pane_drag_is_current`.
    pub(super) topology_signature: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaneDropZone {
    Edge(PaneDockSide),
    Center,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PaneDropTarget {
    Pane {
        pane_id: String,
        zone: PaneDropZone,
        /// Cells to highlight: where the dragged pane will land.
        highlight: Rect,
    },
    Tab {
        tab_id: String,
        highlight: Rect,
    },
}

impl PaneDropTarget {
    fn highlight(&self) -> Rect {
        match self {
            Self::Pane { highlight, .. } | Self::Tab { highlight, .. } => *highlight,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Pane {
                zone: PaneDropZone::Center,
                ..
            } => "swap",
            Self::Pane {
                zone: PaneDropZone::Edge(side),
                ..
            } => match side {
                PaneDockSide::Left => "dock left",
                PaneDockSide::Right => "dock right",
                PaneDockSide::Up => "dock above",
                PaneDockSide::Down => "dock below",
            },
            Self::Tab { .. } => "",
        }
    }
}

#[derive(Debug)]
pub(super) enum ClientPaneDrag {
    /// Button is down on a drag handle but the pointer has not moved far
    /// enough yet; a release here is an ordinary click.
    Pressed {
        source: PaneDragSource,
        handle: PaneDragHandle,
        down: MouseEvent,
    },
    Dragging {
        source: PaneDragSource,
        target: Option<PaneDropTarget>,
    },
    /// Cancelled (Esc or stale layout) while the button is still held: swallow
    /// the rest of the gesture.
    Cancelled,
    /// A click that never became a drag is being handed to the normal mouse path.
    Replaying,
}

/// Zone of `rect` under `point`: the nearest edge when the pointer is within
/// `EDGE_BAND` of it, otherwise the centre.
pub(super) fn drop_zone_at(rect: Rect, point: (u16, u16)) -> Option<PaneDropZone> {
    if !contains(rect, point) {
        return None;
    }
    let fx = (f32::from(point.0 - rect.x) + 0.5) / f32::from(rect.width);
    let fy = (f32::from(point.1 - rect.y) + 0.5) / f32::from(rect.height);
    let nearest = [
        (fx, PaneDockSide::Left),
        (1.0 - fx, PaneDockSide::Right),
        (fy, PaneDockSide::Up),
        (1.0 - fy, PaneDockSide::Down),
    ]
    .into_iter()
    .min_by(|left, right| left.0.total_cmp(&right.0))?;
    Some(if nearest.0 < EDGE_BAND {
        PaneDropZone::Edge(nearest.1)
    } else {
        PaneDropZone::Center
    })
}

/// The half of `rect` the dragged pane takes when docked on `side`.
fn docked_half(rect: Rect, side: PaneDockSide) -> Rect {
    let half_width = (rect.width / 2).max(1);
    let half_height = (rect.height / 2).max(1);
    match side {
        PaneDockSide::Left => Rect::new(rect.x, rect.y, half_width, rect.height),
        PaneDockSide::Right => Rect::new(
            rect.right().saturating_sub(half_width),
            rect.y,
            half_width,
            rect.height,
        ),
        PaneDockSide::Up => Rect::new(rect.x, rect.y, rect.width, half_height),
        PaneDockSide::Down => Rect::new(
            rect.x,
            rect.bottom().saturating_sub(half_height),
            rect.width,
            half_height,
        ),
    }
}

fn beyond_drag_threshold(down: &MouseEvent, mouse: &MouseEvent) -> bool {
    // Cells are about twice as tall as wide: one row or two columns.
    mouse.row != down.row || mouse.column.abs_diff(down.column) >= 2
}

impl ClientShellState {
    /// Whether a pane drag is past its threshold and showing drop zones.
    #[cfg(test)]
    pub(super) fn pane_drag_active(&self) -> bool {
        matches!(self.pane_drag, Some(ClientPaneDrag::Dragging { .. }))
    }

    fn pane_drag_popup_present(&self) -> bool {
        self.popup_pending
            || self.popup_terminal_id.is_some()
            || self.hits.popup.is_some()
            || self
                .pane_surface
                .as_ref()
                .is_some_and(|surface| surface.popup.is_some())
    }

    /// Screen cells of each pane's title text, from the surface the server sent.
    fn pane_title_hit_at(&self, point: (u16, u16)) -> Option<String> {
        let surface = self.pane_surface.as_ref()?;
        self.hits.panes.iter().find_map(|hit| {
            let pane = surface
                .panes
                .iter()
                .find(|pane| pane.pane_id == hit.pane_id)?;
            let title = pane.title_rect?;
            // Hits are the surface rects shifted to the pane area's origin.
            let rect = Rect::new(
                hit.rect
                    .x
                    .saturating_add(title.x.saturating_sub(pane.rect.x)),
                hit.rect
                    .y
                    .saturating_add(title.y.saturating_sub(pane.rect.y)),
                title.width,
                title.height,
            );
            contains(rect, point).then(|| hit.pane_id.clone())
        })
    }

    /// The pane and handle a left press at `mouse` would start dragging, if
    /// dragging is possible right now.
    fn pane_drag_start_at(&self, mouse: &MouseEvent) -> Option<(PaneDragSource, PaneDragHandle)> {
        if !self.config.mouse_capture
            || self.replaying_url_click
            || self.overlay.is_some()
            || self.mode != ClientShellMode::Terminal
            || self.pane_drag_popup_present()
            || self.mobile_layout_active()
        {
            return None;
        }
        let snapshot = self.snapshot.as_deref()?;
        let surface = self.pane_surface.as_ref()?;
        let tab_id = snapshot.focused_tab_id.clone()?;
        // Dragging is off while the tab is zoomed.
        if snapshot
            .tabs
            .iter()
            .any(|tab| tab.tab_id == tab_id && tab.zoomed)
        {
            return None;
        }
        let point = (mouse.column, mouse.row);
        let (pane_id, handle) = if mouse.modifiers.is_empty() {
            (self.pane_title_hit_at(point)?, PaneDragHandle::Title)
        } else if self.config.pane_drag_modifiers == Some(mouse.modifiers) {
            let hit = self
                .hits
                .panes
                .iter()
                .find(|hit| !hit.popup && contains(hit.rect, point))?;
            (hit.pane_id.clone(), PaneDragHandle::Modifier)
        } else {
            return None;
        };
        Some((
            PaneDragSource {
                pane_id,
                tab_id,
                topology_signature: pane_surface_topology_signature(surface),
            },
            handle,
        ))
    }

    /// Same guard as border resize: `None` while the snapshot and surface are
    /// from different projections, `Some(false)` once the layout the drag was
    /// started against is gone (another client changed it, or the tab changed).
    fn pane_drag_is_current(&self, source: &PaneDragSource) -> Option<bool> {
        let snapshot = self.snapshot.as_deref()?;
        let surface = self.pane_surface.as_ref()?;
        if snapshot.revision != surface.projection_revision {
            return None;
        }
        Some(
            snapshot.focused_tab_id.as_deref() == Some(source.tab_id.as_str())
                && pane_surface_topology_signature(surface) == source.topology_signature
                && !snapshot
                    .tabs
                    .iter()
                    .any(|tab| tab.tab_id == source.tab_id && tab.zoomed),
        )
    }

    fn pane_drop_target_at(
        &self,
        source: &PaneDragSource,
        point: (u16, u16),
    ) -> Option<PaneDropTarget> {
        if let Some((rect, tab_id)) = self
            .hits
            .tabs
            .iter()
            .find(|(rect, _)| contains(*rect, point))
        {
            let snapshot = self.snapshot.as_deref()?;
            let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == *tab_id)?;
            // The pane's own tab and zoomed tabs take no drop.
            if tab.tab_id == source.tab_id || tab.zoomed {
                return None;
            }
            // What is inside its box, if it has one.
            let highlight = match rect.height {
                1 => *rect,
                _ => rect.inner(ratatui::layout::Margin::new(1, 1)),
            };
            return Some(PaneDropTarget::Tab {
                tab_id: tab_id.clone(),
                highlight,
            });
        }
        let hit = self
            .hits
            .panes
            .iter()
            .find(|hit| !hit.popup && contains(hit.rect, point))?;
        if hit.pane_id == source.pane_id {
            return None;
        }
        let zone = drop_zone_at(hit.rect, point)?;
        let highlight = match zone {
            PaneDropZone::Edge(side) => docked_half(hit.rect, side),
            PaneDropZone::Center => hit.rect,
        };
        Some(PaneDropTarget::Pane {
            pane_id: hit.pane_id.clone(),
            zone,
            highlight,
        })
    }

    fn push_pane_drop(
        &mut self,
        source: PaneDragSource,
        target: PaneDropTarget,
        outcome: &mut ClientShellInput,
    ) {
        use crate::api::schema::{
            Method, PaneMoveDestination, PaneMoveParams, PaneSwapParams, SplitDirection,
        };
        let method = match target {
            PaneDropTarget::Pane {
                pane_id,
                zone: PaneDropZone::Center,
                ..
            } => Method::PaneSwap(PaneSwapParams {
                source_pane_id: Some(source.pane_id),
                target_pane_id: Some(pane_id),
                ..Default::default()
            }),
            PaneDropTarget::Pane {
                pane_id,
                zone: PaneDropZone::Edge(side),
                ..
            } => Method::PaneMove(PaneMoveParams {
                pane_id: source.pane_id,
                destination: PaneMoveDestination::Tab {
                    tab_id: source.tab_id,
                    target_pane_id: Some(pane_id),
                    split: SplitDirection::Right,
                    side: Some(side),
                    ratio: None,
                },
                focus: true,
            }),
            PaneDropTarget::Tab { tab_id, .. } => Method::PaneMove(PaneMoveParams {
                pane_id: source.pane_id,
                destination: PaneMoveDestination::Tab {
                    tab_id,
                    target_pane_id: None,
                    split: SplitDirection::Right,
                    side: None,
                    ratio: None,
                },
                focus: true,
            }),
        };
        self.push_endpoint_method(method, outcome);
    }

    /// Esc during a pane drag cancels it. Returns whether the key was consumed.
    pub(super) fn cancel_pane_drag(&mut self) -> bool {
        match self.pane_drag {
            Some(ClientPaneDrag::Pressed { .. } | ClientPaneDrag::Dragging { .. }) => {
                self.pane_drag = Some(ClientPaneDrag::Cancelled);
                true
            }
            _ => false,
        }
    }

    /// Runs before the rest of the mouse handling. Returns true when the event
    /// belongs to a pane drag and must not reach panes, selection or chrome.
    pub(super) fn handle_pane_drag_mouse(
        &mut self,
        mouse: MouseEvent,
        outcome: &mut ClientShellInput,
    ) -> bool {
        if matches!(self.pane_drag, Some(ClientPaneDrag::Replaying)) {
            return false;
        }
        if self.pane_drag.is_some() && self.pane_drag_popup_present() {
            // A popup took over the screen: drop the gesture.
            self.pane_drag = None;
            outcome.repaint = true;
            return false;
        }
        let point = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if self.pane_drag.take().is_some() {
                    // The release of the previous gesture never arrived.
                    outcome.repaint = true;
                }
                let Some((source, handle)) = self.pane_drag_start_at(&mouse) else {
                    return false;
                };
                self.pane_drag = Some(ClientPaneDrag::Pressed {
                    source,
                    handle,
                    down: mouse,
                });
                true
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.pane_drag.take() {
                None => false,
                Some(ClientPaneDrag::Pressed {
                    source,
                    handle,
                    down,
                }) => {
                    if beyond_drag_threshold(&down, &mouse) {
                        if self.selection.take().is_some() {
                            self.stop_selection_autoscroll();
                        }
                        let target = self.pane_drop_target_at(&source, point);
                        self.pane_drag = Some(ClientPaneDrag::Dragging { source, target });
                        outcome.repaint = true;
                    } else {
                        self.pane_drag = Some(ClientPaneDrag::Pressed {
                            source,
                            handle,
                            down,
                        });
                    }
                    true
                }
                Some(ClientPaneDrag::Dragging { source, target }) => {
                    match self.pane_drag_is_current(&source) {
                        Some(true) => {
                            let next = self.pane_drop_target_at(&source, point);
                            outcome.repaint |= next != target;
                            self.pane_drag = Some(ClientPaneDrag::Dragging {
                                source,
                                target: next,
                            });
                        }
                        Some(false) => {
                            self.pane_drag = Some(ClientPaneDrag::Cancelled);
                            outcome.repaint = true;
                        }
                        None => {
                            self.pane_drag = Some(ClientPaneDrag::Dragging { source, target });
                        }
                    }
                    true
                }
                Some(other) => {
                    self.pane_drag = Some(other);
                    true
                }
            },
            MouseEventKind::Up(MouseButton::Left) => match self.pane_drag.take() {
                None => false,
                Some(ClientPaneDrag::Pressed {
                    source,
                    handle,
                    down,
                }) => {
                    match handle {
                        // A click on the title is a click on the pane's frame.
                        PaneDragHandle::Title => {
                            self.push_endpoint_method(
                                crate::api::schema::Method::PaneFocus(
                                    crate::api::schema::PaneTarget {
                                        pane_id: source.pane_id,
                                    },
                                ),
                                outcome,
                            );
                        }
                        // A modifier click goes where it would have gone without
                        // drag support: the pane's program, or selection.
                        PaneDragHandle::Modifier => {
                            self.pane_drag = Some(ClientPaneDrag::Replaying);
                            self.handle_mouse(down, outcome);
                            self.handle_mouse(mouse, outcome);
                            self.pane_drag = None;
                        }
                    }
                    true
                }
                Some(ClientPaneDrag::Dragging { source, .. }) => {
                    // Only a drop computed against the layout still on screen is sent.
                    if self.pane_drag_is_current(&source) == Some(true) {
                        if let Some(target) = self.pane_drop_target_at(&source, point) {
                            self.push_pane_drop(source, target, outcome);
                        }
                    }
                    outcome.repaint = true;
                    true
                }
                Some(ClientPaneDrag::Cancelled | ClientPaneDrag::Replaying) => true,
            },
            // Nothing else reaches panes or chrome while a drag shows its zones.
            _ => matches!(
                self.pane_drag,
                Some(ClientPaneDrag::Dragging { .. } | ClientPaneDrag::Cancelled)
            ),
        }
    }

    /// Paints the zone (or tab) the dragged pane would land on.
    pub(super) fn render_pane_drag_overlay(
        &self,
        frame: &mut FrameData,
        occlusion: &mut crate::kitty_graphics::surface::Occlusion,
    ) -> Option<()> {
        let Some(ClientPaneDrag::Dragging {
            target: Some(target),
            ..
        }) = self.pane_drag.as_ref()
        else {
            return Some(());
        };
        let cursor = frame.cursor.clone();
        let mut composed = frame.to_ratatui_buffer()?;
        let rect = target.highlight().intersection(composed.area);
        if rect.is_empty() {
            return Some(());
        }
        occlusion.cover(rect);
        let palette = &self.config.palette;
        let style = Style::default()
            .bg(palette.accent)
            .fg(palette.accent_fg.unwrap_or(palette.panel_bg));
        composed.set_style(rect, style);
        let label = target.label();
        let label_width = label.len() as u16;
        if label_width > 0 && label_width <= rect.width {
            composed.set_string(
                rect.x + (rect.width - label_width) / 2,
                rect.y + rect.height / 2,
                label,
                style.add_modifier(Modifier::BOLD),
            );
        }
        frame.replace_from_ratatui_buffer_preserving_effects(&composed, cursor);
        Some(())
    }
}
