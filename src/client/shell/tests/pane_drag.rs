use super::*;
use crate::api::schema::{Method, PaneDockSide, PaneMoveDestination};

/// Pane area of an 80x19 surface, as composed at 106x20.
const SURFACE: SurfaceRect = SurfaceRect {
    x: 0,
    y: 0,
    width: 80,
    height: 19,
};

fn pane(id: &str, rect: SurfaceRect, title_rect: Option<SurfaceRect>) -> PaneSurfacePane {
    PaneSurfacePane {
        pane_id: id.into(),
        content_revision: 0,
        rect,
        inner_rect: SurfaceRect {
            x: rect.x + 1,
            y: rect.y + 1,
            width: rect.width - 2,
            height: rect.height - 2,
        },
        scrollbar_rect: None,
        scroll: None,
        focused: id == "pane_1",
        mouse_reporting: false,
        sgr_pixel_mouse: false,
        alternate_screen_active: false,
        pixel_width: 0,
        pixel_height: 0,
        title_rect,
    }
}

fn rect(x: u16, y: u16, width: u16, height: u16) -> SurfaceRect {
    SurfaceRect {
        x,
        y,
        width,
        height,
    }
}

/// pane_1 | pane_2, each with a five-cell title on its top border.
fn side_by_side_surface() -> PaneSurfaceFrame {
    let mut frame = surface();
    frame.frame = FrameData::from_ratatui_buffer_with_hyperlinks(
        &Buffer::empty(Rect::new(0, 0, SURFACE.width, SURFACE.height)),
        None,
        &[],
    );
    frame.panes = vec![
        pane("pane_1", rect(0, 0, 40, 19), Some(rect(2, 0, 5, 1))),
        pane("pane_2", rect(40, 0, 40, 19), Some(rect(42, 0, 5, 1))),
    ];
    frame.splits = vec![PaneSurfaceSplit {
        direction: PaneSurfaceSplitDirection::Horizontal,
        pos: 40,
        area: SURFACE,
        hit_rect: rect(40, 0, 1, 19),
        path: Vec::new(),
    }];
    frame
}

/// pane_1 above pane_2: pane_2's title row is also the resize handle.
fn stacked_surface() -> PaneSurfaceFrame {
    let mut frame = side_by_side_surface();
    frame.panes = vec![
        pane("pane_1", rect(0, 0, 80, 9), Some(rect(2, 0, 5, 1))),
        pane("pane_2", rect(0, 9, 80, 10), Some(rect(2, 9, 5, 1))),
    ];
    frame.splits = vec![PaneSurfaceSplit {
        direction: PaneSurfaceSplitDirection::Vertical,
        pos: 9,
        area: SURFACE,
        hit_rect: rect(0, 9, 80, 1),
        path: Vec::new(),
    }];
    frame
}

fn two_pane_snapshot() -> ClientShellSnapshot {
    let mut projected = snapshot();
    let mut second = projected.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.focused = false;
    projected.panes.push(second);
    let mut tab = projected.tabs[0].clone();
    tab.tab_id = "tab_2".into();
    tab.number = 2;
    tab.label = "2".into();
    tab.focused = false;
    projected.tabs.push(tab);
    projected
}

fn drag_state_with(surface: PaneSurfaceFrame) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_pane_snapshot()));
    state.set_pane_surface(surface);
    state.compose(106, 20).expect("pane frame");
    assert_eq!(state.hits.panes.len(), 2);
    assert_eq!(state.hits.tabs.len(), 2);
    state
}

fn drag_state() -> ClientShellState {
    drag_state_with(side_by_side_surface())
}

fn send(
    state: &mut ClientShellState,
    kind: MouseEventKind,
    point: (u16, u16),
    modifiers: KeyModifiers,
) -> ClientShellInput {
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind,
        column: point.0,
        row: point.1,
        modifiers,
    })])
}

const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);
const ALT: KeyModifiers = KeyModifiers::ALT;
const PLAIN: KeyModifiers = KeyModifiers::empty();

fn methods(outcome: &ClientShellInput) -> Vec<&Method> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => Some(&request.method),
            _ => None,
        })
        .collect()
}

fn hit(state: &ClientShellState, pane_id: &str) -> PaneHit {
    state
        .hits
        .panes
        .iter()
        .find(|hit| hit.pane_id == pane_id)
        .expect("pane hit")
        .clone()
}

fn inside(state: &ClientShellState, pane_id: &str) -> (u16, u16) {
    let hit = hit(state, pane_id);
    (
        hit.rect.x + hit.rect.width / 2,
        hit.rect.y + hit.rect.height / 2,
    )
}

/// Alt-drags pane_1 to `to` and returns the outcome of the release there.
fn alt_drag_pane_1(state: &mut ClientShellState, to: (u16, u16)) -> ClientShellInput {
    let from = inside(state, "pane_1");
    let down = send(state, DOWN, from, ALT);
    assert!(down.actions.is_empty() && down.requests.is_empty());
    let moved = send(state, DRAG, to, ALT);
    assert!(moved.actions.is_empty() && moved.requests.is_empty());
    assert!(state.pane_drag_active());
    send(state, UP, to, ALT)
}

fn accent_at(state: &mut ClientShellState, point: (u16, u16)) -> bool {
    let mut cell = ratatui::buffer::Cell::default();
    cell.set_style(Style::default().bg(state.config.palette.accent));
    let accent = crate::protocol::CellData::from_ratatui_cell(&cell).bg;
    let composed = state.compose(106, 20).expect("drag frame");
    let frame = &composed.frame;
    frame.cells[usize::from(point.1) * usize::from(frame.width) + usize::from(point.0)].bg == accent
}

#[test]
fn drop_zones_are_the_outer_quarter_bands_and_the_centre() {
    use super::super::pane_drag::{drop_zone_at, PaneDropZone};
    let area = Rect::new(10, 5, 40, 20);
    let edge = |side| Some(PaneDropZone::Edge(side));
    assert_eq!(drop_zone_at(area, (10, 15)), edge(PaneDockSide::Left));
    assert_eq!(drop_zone_at(area, (19, 15)), edge(PaneDockSide::Left));
    assert_eq!(drop_zone_at(area, (20, 15)), Some(PaneDropZone::Center));
    assert_eq!(drop_zone_at(area, (29, 15)), Some(PaneDropZone::Center));
    assert_eq!(drop_zone_at(area, (40, 15)), edge(PaneDockSide::Right));
    assert_eq!(drop_zone_at(area, (49, 15)), edge(PaneDockSide::Right));
    assert_eq!(drop_zone_at(area, (30, 5)), edge(PaneDockSide::Up));
    assert_eq!(drop_zone_at(area, (30, 9)), edge(PaneDockSide::Up));
    assert_eq!(drop_zone_at(area, (30, 10)), Some(PaneDropZone::Center));
    assert_eq!(drop_zone_at(area, (30, 24)), edge(PaneDockSide::Down));
    assert_eq!(drop_zone_at(area, (50, 15)), None);
    assert_eq!(drop_zone_at(area, (30, 4)), None);
}

#[test]
fn modifier_drag_docks_on_the_edge_under_the_pointer() {
    for side in [
        PaneDockSide::Left,
        PaneDockSide::Right,
        PaneDockSide::Up,
        PaneDockSide::Down,
    ] {
        let mut state = drag_state();
        let target = hit(&state, "pane_2").rect;
        let centre = inside(&state, "pane_2");
        let to = match side {
            PaneDockSide::Left => (target.x + 1, centre.1),
            PaneDockSide::Right => (target.right() - 2, centre.1),
            PaneDockSide::Up => (centre.0, target.y + 1),
            PaneDockSide::Down => (centre.0, target.bottom() - 2),
        };
        let from = inside(&state, "pane_1");
        send(&mut state, DOWN, from, ALT);
        let moved = send(&mut state, DRAG, to, ALT);
        assert!(moved.repaint, "{side:?}");
        assert!(accent_at(&mut state, to), "{side:?}: zone is highlighted");
        // The opposite half of the target stays unpainted.
        let opposite = (
            target.x + target.right() - 1 - to.0,
            target.y + target.bottom() - 1 - to.1,
        );
        assert!(!accent_at(&mut state, opposite), "{side:?}");

        let release = send(&mut state, UP, to, ALT);
        let [Method::PaneMove(params)] = methods(&release)[..] else {
            panic!(
                "{side:?}: expected one pane.move, got {:?}",
                release.actions
            );
        };
        assert_eq!(params.pane_id, "pane_1");
        assert!(params.focus);
        assert!(matches!(
            &params.destination,
            PaneMoveDestination::Tab { tab_id, target_pane_id, side: dock, .. }
                if tab_id == "tab_1"
                    && target_pane_id.as_deref() == Some("pane_2")
                    && *dock == Some(side)
        ));
        assert!(!state.pane_drag_active());
        assert!(
            !accent_at(&mut state, to),
            "highlight is gone after the drop"
        );
    }
}

#[test]
fn modifier_drag_to_the_centre_swaps_the_panes() {
    let mut state = drag_state();
    let to = inside(&state, "pane_2");
    let from = inside(&state, "pane_1");
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    let whole = hit(&state, "pane_2").rect;
    assert!(accent_at(&mut state, (whole.x, whole.y)));
    assert!(accent_at(
        &mut state,
        (whole.right() - 1, whole.bottom() - 1)
    ));
    let release = send(&mut state, UP, to, ALT);
    let [Method::PaneSwap(params)] = methods(&release)[..] else {
        panic!("expected one pane.swap, got {:?}", release.actions);
    };
    assert_eq!(params.source_pane_id.as_deref(), Some("pane_1"));
    assert_eq!(params.target_pane_id.as_deref(), Some("pane_2"));
}

#[test]
fn drop_on_a_tab_moves_the_pane_there_and_own_tab_takes_no_drop() {
    let mut state = drag_state();
    let (other_rect, _) = state
        .hits
        .tabs
        .iter()
        .find(|(_, tab_id)| tab_id == "tab_2")
        .cloned()
        .unwrap();
    let to = (other_rect.x, other_rect.y);
    let from = inside(&state, "pane_1");
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    assert!(accent_at(&mut state, to), "the tab is highlighted");
    let release = send(&mut state, UP, to, ALT);
    let [Method::PaneMove(params)] = methods(&release)[..] else {
        panic!("expected one pane.move, got {:?}", release.actions);
    };
    assert_eq!(params.pane_id, "pane_1");
    assert!(matches!(
        &params.destination,
        PaneMoveDestination::Tab { tab_id, target_pane_id: None, side: None, .. }
            if tab_id == "tab_2"
    ));

    let mut state = drag_state();
    let (own_rect, _) = state
        .hits
        .tabs
        .iter()
        .find(|(_, tab_id)| tab_id == "tab_1")
        .cloned()
        .unwrap();
    let release = alt_drag_pane_1(&mut state, (own_rect.x, own_rect.y));
    assert!(release.actions.is_empty() && release.requests.is_empty());
}

#[test]
fn release_outside_any_zone_or_on_the_dragged_pane_cancels() {
    let mut state = drag_state();
    // Column 0 is the sidebar.
    let release = alt_drag_pane_1(&mut state, (0, 5));
    assert!(release.actions.is_empty() && release.requests.is_empty());
    assert!(state.pane_drag.is_none());

    let mut state = drag_state();
    let own = hit(&state, "pane_1").rect;
    let release = alt_drag_pane_1(&mut state, (own.x + 1, own.y + 1));
    assert!(release.actions.is_empty() && release.requests.is_empty());
}

#[test]
fn a_press_that_stays_within_the_threshold_is_an_ordinary_click() {
    for nudge in [0, 1] {
        let mut state = drag_state();
        let from = inside(&state, "pane_2");
        let down = send(&mut state, DOWN, from, ALT);
        assert!(down.actions.is_empty());
        let to = (from.0 + nudge, from.1);
        if nudge > 0 {
            send(&mut state, DRAG, to, ALT);
        }
        assert!(!state.pane_drag_active());
        let release = send(&mut state, UP, to, ALT);
        let [Method::PaneFocus(target)] = methods(&release)[..] else {
            panic!("expected the click to focus, got {:?}", release.actions);
        };
        assert_eq!(target.pane_id, "pane_2");
        assert!(state.pane_drag.is_none());
        assert!(state.selection.is_none());
    }
}

#[test]
fn title_text_starts_a_drag_and_the_rest_of_that_row_still_resizes() {
    let mut state = drag_state_with(stacked_surface());
    let lower = hit(&state, "pane_2").rect;
    let title = (lower.x + 3, lower.y);

    // On the title text: a pane drag, not a resize.
    let down = send(&mut state, DOWN, title, PLAIN);
    assert!(down.actions.is_empty());
    assert!(state.chrome_drag.is_none());
    let to = inside(&state, "pane_1");
    send(&mut state, DRAG, to, PLAIN);
    assert!(state.pane_drag_active());
    let release = send(&mut state, UP, to, PLAIN);
    let [Method::PaneSwap(params)] = methods(&release)[..] else {
        panic!("expected one pane.swap, got {:?}", release.actions);
    };
    assert_eq!(params.source_pane_id.as_deref(), Some("pane_2"));
    assert_eq!(params.target_pane_id.as_deref(), Some("pane_1"));

    // Beside the title text on the same row: the border resize.
    let mut state = drag_state_with(stacked_surface());
    send(&mut state, DOWN, (lower.x + 20, lower.y), PLAIN);
    assert!(state.pane_drag.is_none());
    assert!(matches!(
        state.chrome_drag,
        Some(ClientChromeDrag::PaneSplit { .. })
    ));
    let resize = send(&mut state, DRAG, (lower.x + 20, lower.y + 3), PLAIN);
    assert!(matches!(
        methods(&resize)[..],
        [Method::LayoutSetSplitRatio(_)]
    ));

    // A click on the title that never moves focuses the pane.
    let mut state = drag_state_with(stacked_surface());
    send(&mut state, DOWN, title, PLAIN);
    let release = send(&mut state, UP, title, PLAIN);
    let [Method::PaneFocus(target)] = methods(&release)[..] else {
        panic!("expected focus, got {:?}", release.actions);
    };
    assert_eq!(target.pane_id, "pane_2");
}

#[test]
fn pane_without_a_title_has_no_plain_drag_handle() {
    let mut surface = side_by_side_surface();
    surface.panes[0].title_rect = None;
    let mut state = drag_state_with(surface);
    let top = hit(&state, "pane_1").rect;
    let down = send(&mut state, DOWN, (top.x + 3, top.y), PLAIN);
    assert!(state.pane_drag.is_none());
    assert!(matches!(methods(&down)[..], [Method::PaneFocus(_)]));
}

#[test]
fn esc_cancels_a_drag_and_the_release_does_nothing() {
    let mut state = drag_state();
    let to = inside(&state, "pane_2");
    let from = inside(&state, "pane_1");
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    assert!(accent_at(&mut state, to));

    let escape = state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
        KeyCode::Esc,
        KeyModifiers::empty(),
    ))]);
    assert!(escape.repaint);
    assert!(
        escape.requests.is_empty() && escape.actions.is_empty(),
        "Esc is not forwarded to the pane"
    );
    assert!(!state.pane_drag_active());
    assert!(!accent_at(&mut state, to));

    let still_held = send(&mut state, DRAG, to, ALT);
    assert!(still_held.actions.is_empty() && still_held.requests.is_empty());
    assert!(!state.pane_drag_active());
    let release = send(&mut state, UP, to, ALT);
    assert!(release.actions.is_empty() && release.requests.is_empty());
    assert!(state.pane_drag.is_none());
    assert!(state.selection.is_none());
}

#[test]
fn zoomed_tab_and_popup_disable_dragging() {
    // Zoomed source tab: Alt+press is an ordinary press.
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let mut projected = two_pane_snapshot();
    projected.tabs[0].zoomed = true;
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(side_by_side_surface());
    state.compose(106, 20).expect("pane frame");
    let from = inside(&state, "pane_1");
    let down = send(&mut state, DOWN, from, ALT);
    assert!(state.pane_drag.is_none());
    assert!(matches!(methods(&down)[..], [Method::PaneFocus(_)]));

    // A zoomed tab is not a drop target either.
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let mut projected = two_pane_snapshot();
    projected.tabs[1].zoomed = true;
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(side_by_side_surface());
    state.compose(106, 20).expect("pane frame");
    let (other_rect, _) = state.hits.tabs[1].clone();
    let release = alt_drag_pane_1(&mut state, (other_rect.x, other_rect.y));
    assert!(release.actions.is_empty());

    // A popup pane: no drag can start, on the popup or on a pane behind it.
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_pane_snapshot()));
    let mut with_popup = side_by_side_surface();
    with_popup.popup = surface_with_popup().popup;
    state.set_pane_surface(with_popup);
    state.compose(106, 20).expect("popup frame");
    let popup = state.hits.popup.clone().expect("popup hit");
    for point in [(popup.inner_rect.x, popup.inner_rect.y), (27, 2)] {
        send(&mut state, DOWN, point, ALT);
        assert!(state.pane_drag.is_none());
        send(&mut state, DRAG, (point.0 + 5, point.1 + 3), ALT);
        assert!(!state.pane_drag_active());
        let release = send(&mut state, UP, (point.0 + 5, point.1 + 3), ALT);
        assert!(methods(&release).is_empty());
    }
}

#[test]
fn popup_appearing_mid_drag_drops_the_gesture() {
    let mut state = drag_state();
    let to = inside(&state, "pane_2");
    let from = inside(&state, "pane_1");
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    assert!(state.pane_drag_active());

    let mut with_popup = side_by_side_surface();
    with_popup.surface_revision = 2;
    with_popup.popup = surface_with_popup().popup;
    state.set_pane_surface(with_popup);
    state.compose(106, 20).expect("popup frame");
    let release = send(&mut state, UP, to, ALT);
    assert!(methods(&release).is_empty());
    assert!(state.pane_drag.is_none());
}

#[test]
fn drop_is_rejected_when_the_layout_changed_during_the_drag() {
    // Another client closed pane_2's neighbour / split a pane: new topology.
    let mut state = drag_state();
    let to = inside(&state, "pane_2");
    let from = inside(&state, "pane_1");
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    assert!(state.pane_drag_active());

    let mut replacement = two_pane_snapshot();
    replacement.revision = 2;
    let mut third = replacement.panes[0].clone();
    third.pane_id = "pane_3".into();
    third.focused = false;
    replacement.panes.push(third);
    let mut changed = side_by_side_surface();
    changed.projection_revision = 2;
    changed.panes[1].rect = rect(40, 0, 40, 9);
    changed.panes[1].inner_rect = rect(41, 1, 38, 7);
    changed
        .panes
        .push(pane("pane_3", rect(40, 9, 40, 10), None));
    changed.splits.push(PaneSurfaceSplit {
        direction: PaneSurfaceSplitDirection::Vertical,
        pos: 9,
        area: rect(40, 0, 40, 19),
        hit_rect: rect(40, 9, 40, 1),
        path: vec![true],
    });
    state.set_snapshot(Box::new(replacement));
    state.set_pane_surface(changed);
    state.compose(106, 20).expect("changed frame");

    let release = send(&mut state, UP, to, ALT);
    assert!(
        release.actions.is_empty() && release.requests.is_empty(),
        "a drop computed against a stale layout must not be sent"
    );
    assert!(state.pane_drag.is_none());

    // The same change seen by a drag event cancels the drag at once.
    let mut state = drag_state();
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    let mut replacement = two_pane_snapshot();
    replacement.revision = 2;
    replacement.focused_tab_id = Some("tab_2".into());
    let mut other_tab = side_by_side_surface();
    other_tab.projection_revision = 2;
    state.set_snapshot(Box::new(replacement));
    state.set_pane_surface(other_tab);
    state.compose(106, 20).expect("other tab frame");
    send(&mut state, DRAG, (to.0 + 1, to.1), ALT);
    assert!(!state.pane_drag_active());
    assert!(!accent_at(&mut state, to));
    let release = send(&mut state, UP, to, ALT);
    assert!(release.actions.is_empty() && release.requests.is_empty());
}

#[test]
fn drop_waits_out_a_snapshot_and_surface_from_different_projections() {
    let mut state = drag_state();
    let to = inside(&state, "pane_2");
    let from = inside(&state, "pane_1");
    send(&mut state, DOWN, from, ALT);
    send(&mut state, DRAG, to, ALT);
    // Snapshot moved on; its surface has not arrived yet.
    let mut replacement = two_pane_snapshot();
    replacement.revision = 2;
    state.set_snapshot(Box::new(replacement));
    let release = send(&mut state, UP, to, ALT);
    assert!(release.actions.is_empty() && release.requests.is_empty());
}

#[test]
fn mouse_reporting_pane_gets_plain_drags_but_not_modifier_drags() {
    let reporting = || {
        let mut surface = side_by_side_surface();
        surface.panes[0].mouse_reporting = true;
        drag_state_with(surface)
    };

    // Without the modifier the program in the pane gets the whole gesture.
    let mut state = reporting();
    let from = inside(&state, "pane_1");
    let to = inside(&state, "pane_2");
    let down = send(&mut state, DOWN, from, PLAIN);
    assert!(matches!(
        &down.requests[..],
        [ClientMessage::ClientShellPaneInput { pane_id, .. }] if pane_id == "pane_1"
    ));
    assert!(state.pane_drag.is_none());
    let moved = send(&mut state, DRAG, to, PLAIN);
    assert!(matches!(
        &moved.requests[..],
        [ClientMessage::ClientShellPaneInput { pane_id, .. }] if pane_id == "pane_1"
    ));
    assert!(!state.pane_drag_active());
    let release = send(&mut state, UP, to, PLAIN);
    assert!(methods(&release)
        .iter()
        .all(|method| !matches!(method, Method::PaneMove(_) | Method::PaneSwap(_))));

    // With the modifier the drag is Liska's: nothing is forwarded.
    let mut state = reporting();
    let down = send(&mut state, DOWN, from, ALT);
    assert!(down.requests.is_empty() && down.actions.is_empty());
    let moved = send(&mut state, DRAG, to, ALT);
    assert!(moved.requests.is_empty());
    assert!(state.pane_drag_active());
    let release = send(&mut state, UP, to, ALT);
    assert!(release.requests.is_empty());
    assert!(matches!(methods(&release)[..], [Method::PaneSwap(_)]));
    assert!(state.pane_mouse_gesture.is_none());

    // A modifier click that never moves still reaches the program, on release.
    let mut state = reporting();
    send(&mut state, DOWN, from, ALT);
    let release = send(&mut state, UP, from, ALT);
    let [ClientMessage::ClientShellPaneInput { pane_id, events }] = &release.requests[..] else {
        panic!(
            "expected the click to be forwarded, got {:?}",
            release.requests
        );
    };
    assert_eq!(pane_id, "pane_1");
    assert_eq!(events.len(), 2, "press and release");
    assert!(state.pane_mouse_gesture.is_none());
    assert!(state.pane_drag.is_none());
}

#[test]
fn modifier_is_configurable_and_none_turns_the_modifier_drag_off() {
    let mut state = drag_state();
    state.config.pane_drag_modifiers = None;
    let from = inside(&state, "pane_1");
    let down = send(&mut state, DOWN, from, ALT);
    assert!(state.pane_drag.is_none());
    assert!(matches!(methods(&down)[..], [Method::PaneFocus(_)]));

    let mut state = drag_state();
    state.config.pane_drag_modifiers = Some(KeyModifiers::SUPER);
    send(&mut state, DOWN, from, ALT);
    assert!(state.pane_drag.is_none());
    let release = send(&mut state, UP, from, ALT);
    assert!(methods(&release).is_empty());
    let to = inside(&state, "pane_2");
    send(&mut state, DOWN, from, KeyModifiers::SUPER);
    send(&mut state, DRAG, to, KeyModifiers::SUPER);
    assert!(state.pane_drag_active());
}
