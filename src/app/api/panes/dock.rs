//! Re-docking a pane inside its own tab (`pane.move` with a target pane in
//! the source tab). The pane state never leaves the tab, so the move is
//! all-or-nothing: every refusal leaves the layout exactly as it was.

use crate::api::schema::{
    EventData, EventEnvelope, EventKind, PaneMoveReason, PaneMoveResult, ResponseResult,
};
use crate::app::App;
use crate::layout::PaneId;

use super::{encode_error, encode_success, encode_unchanged_pane_move};

pub(super) struct SameTabDock<'a> {
    pub(super) ws_idx: usize,
    pub(super) tab_idx: usize,
    pub(super) pane_id: PaneId,
    pub(super) raw_target: &'a str,
    pub(super) tab_id: &'a str,
    pub(super) direction: ratatui::layout::Direction,
    pub(super) moved_first: bool,
    pub(super) ratio: f32,
    pub(super) focus: bool,
    pub(super) previous_pane_id: String,
    pub(super) previous_workspace_id: String,
    pub(super) previous_tab_id: String,
}

impl App {
    pub(super) fn handle_same_tab_pane_dock(
        &mut self,
        id: String,
        dock: SameTabDock<'_>,
    ) -> String {
        let SameTabDock {
            ws_idx,
            tab_idx,
            pane_id,
            raw_target,
            tab_id,
            direction,
            moved_first,
            ratio,
            focus,
            previous_pane_id,
            previous_workspace_id,
            previous_tab_id,
        } = dock;
        let Some((target_ws_idx, target_pane_id)) = self.parse_pane_id(raw_target) else {
            return encode_error(
                id,
                "target_pane_not_found",
                format!("target pane {raw_target} not found"),
            );
        };
        if target_ws_idx != ws_idx
            || self.state.workspaces[ws_idx].find_tab_index_for_pane(target_pane_id)
                != Some(tab_idx)
        {
            return encode_error(
                id,
                "target_pane_not_found",
                format!("target pane {raw_target} is not in tab {tab_id}"),
            );
        }
        if target_pane_id == pane_id {
            let Some(layout) = self.pane_layout_snapshot(ws_idx, tab_idx) else {
                return encode_error(id, "pane_layout_unavailable", "pane layout unavailable");
            };
            let Some(pane) = self.pane_info(ws_idx, pane_id) else {
                return encode_error(id, "pane_not_found", "source pane not found");
            };
            return encode_unchanged_pane_move(
                id,
                PaneMoveReason::SamePane,
                previous_pane_id,
                previous_workspace_id,
                previous_tab_id,
                pane,
                Some(layout.clone()),
                layout,
            );
        }

        let previous_focus = self.state.current_pane_focus_target();
        let docked = self.state.workspaces[ws_idx].tabs[tab_idx].dock_pane(
            pane_id,
            target_pane_id,
            direction,
            moved_first,
            ratio,
            focus,
        );
        if !docked {
            return encode_error(id, "pane_move_failed", "pane could not be docked");
        }
        if focus {
            self.state.switch_workspace_tab(ws_idx, tab_idx);
            self.state
                .record_pane_focus_change(previous_focus, ws_idx, pane_id);
            self.state.mode = crate::app::Mode::Terminal;
        }
        self.state.mark_session_dirty();
        self.schedule_session_save();

        let Some(pane) = self.pane_info(ws_idx, pane_id) else {
            return encode_error(id, "pane_move_failed", "moved pane is unavailable");
        };
        let Some(layout) = self.pane_layout_snapshot(ws_idx, tab_idx) else {
            return encode_error(id, "pane_layout_unavailable", "pane layout unavailable");
        };
        let focused_pane_id = layout.focused_pane_id.clone();
        let move_result = PaneMoveResult {
            changed: true,
            reason: None,
            previous_pane_id: previous_pane_id.clone(),
            previous_workspace_id: previous_workspace_id.clone(),
            previous_tab_id: previous_tab_id.clone(),
            pane: Box::new(pane.clone()),
            source_layout: Some(Box::new(layout.clone())),
            target_layout: Box::new(layout.clone()),
            created_workspace: None,
            created_tab: None,
            closed_workspace_id: None,
            closed_tab_id: None,
            focused_pane_id,
        };
        self.emit_event(EventEnvelope {
            event: EventKind::PaneMoved,
            data: EventData::PaneMoved {
                previous_pane_id,
                previous_workspace_id,
                previous_tab_id,
                pane: Box::new(pane),
                created_workspace: None,
                created_tab: None,
                closed_workspace_id: None,
                closed_tab_id: None,
            },
        });
        self.emit_layout_updated_snapshot(layout);

        encode_success(id, ResponseResult::PaneMove { move_result })
    }
}

#[cfg(test)]
mod tests {
    use ratatui::layout::{Direction, Rect};

    use crate::api::schema::{
        ErrorResponse, PaneDockSide, PaneMoveDestination, PaneMoveParams, PaneMoveReason,
        PaneMoveResult, ResponseResult, SplitDirection, SuccessResponse,
    };
    use crate::app::App;
    use crate::config::Config;
    use crate::layout::PaneId;
    use crate::workspace::Workspace;

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        width: 100,
        height: 40,
    };

    /// One workspace: tab 0 holds panes a | b side by side, tab 1 holds c.
    fn app_with_two_tabs() -> (App, [PaneId; 3]) {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        let mut ws = Workspace::test_new("dock");
        let a = ws.tabs[0].root_pane;
        let b = ws.test_split(Direction::Horizontal);
        let other = ws.test_add_tab(Some("other"));
        let c = ws.tabs[other].root_pane;
        ws.switch_tab(0);
        app.state.workspaces = vec![ws];
        app.state.ensure_test_terminals();
        app.state.active = Some(0);
        (app, [a, b, c])
    }

    fn rect_of(app: &App, tab_idx: usize, pane: PaneId) -> Rect {
        app.state.workspaces[0].tabs[tab_idx]
            .layout
            .panes(AREA)
            .into_iter()
            .find(|info| info.id == pane)
            .expect("pane is in the tab layout")
            .rect
    }

    fn layout_rects(app: &App) -> Vec<Vec<(PaneId, Rect)>> {
        app.state.workspaces[0]
            .tabs
            .iter()
            .map(|tab| {
                tab.layout
                    .panes(AREA)
                    .into_iter()
                    .map(|info| (info.id, info.rect))
                    .collect()
            })
            .collect()
    }

    fn move_to(
        app: &mut App,
        pane: PaneId,
        tab_idx: usize,
        target: Option<PaneId>,
        side: Option<PaneDockSide>,
    ) -> Result<PaneMoveResult, ErrorResponse> {
        let params = PaneMoveParams {
            pane_id: app.public_pane_id(0, pane).unwrap(),
            destination: PaneMoveDestination::Tab {
                tab_id: app.public_tab_id(0, tab_idx).unwrap(),
                target_pane_id: target.map(|target| app.public_pane_id(0, target).unwrap()),
                split: SplitDirection::Right,
                side,
                ratio: None,
            },
            focus: true,
        };
        let response = app.handle_pane_move("req".into(), params);
        match serde_json::from_str::<SuccessResponse>(&response) {
            Ok(SuccessResponse {
                result: ResponseResult::PaneMove { move_result },
                ..
            }) => Ok(move_result),
            Ok(other) => panic!("expected pane move response, got {other:?}"),
            Err(_) => Err(serde_json::from_str(&response).expect("error response")),
        }
    }

    fn assert_on_side(moved: Rect, target: Rect, side: PaneDockSide) {
        match side {
            PaneDockSide::Left => assert!(moved.x < target.x && moved.y == target.y),
            PaneDockSide::Right => assert!(moved.x > target.x && moved.y == target.y),
            PaneDockSide::Up => assert!(moved.y < target.y && moved.x == target.x),
            PaneDockSide::Down => assert!(moved.y > target.y && moved.x == target.x),
        }
    }

    const SIDES: [PaneDockSide; 4] = [
        PaneDockSide::Left,
        PaneDockSide::Right,
        PaneDockSide::Up,
        PaneDockSide::Down,
    ];

    #[test]
    fn same_tab_dock_places_the_pane_on_each_side_and_keeps_its_terminal() {
        for side in SIDES {
            let (mut app, [a, b, _]) = app_with_two_tabs();
            let terminal = app.state.workspaces[0].tabs[0]
                .terminal_id(b)
                .unwrap()
                .clone();
            let tab_id = app.public_tab_id(0, 0).unwrap();
            let pane_public = app.public_pane_id(0, b).unwrap();

            let moved = move_to(&mut app, b, 0, Some(a), Some(side)).unwrap();

            assert!(moved.changed, "{side:?}");
            assert_eq!(moved.reason, None);
            assert_eq!(moved.pane.pane_id, pane_public, "public id is kept");
            assert_eq!(moved.pane.tab_id, tab_id);
            assert_eq!(moved.pane.terminal_id, terminal.to_string());
            assert_eq!(moved.closed_tab_id, None);
            assert_eq!(moved.created_tab, None);
            let tab = &app.state.workspaces[0].tabs[0];
            assert_eq!(tab.layout.pane_count(), 2);
            assert_eq!(tab.terminal_id(b), Some(&terminal));
            assert_eq!(tab.layout.focused(), b);
            assert_on_side(rect_of(&app, 0, b), rect_of(&app, 0, a), side);
            assert_eq!(app.state.workspaces[0].tabs.len(), 2);
            app.state.workspaces[0].assert_invariants_for_test();
        }
    }

    #[test]
    fn same_tab_dock_moves_a_pane_across_a_three_pane_tree() {
        let (mut app, [a, b, _]) = app_with_two_tabs();
        // a | (b / d): dock a below d, leaving b / (d / a).
        app.state.workspaces[0].tabs[0].layout.focus_pane(b);
        let d = app.state.workspaces[0].test_split(Direction::Vertical);
        app.state.ensure_test_terminals();

        let moved = move_to(&mut app, a, 0, Some(d), Some(PaneDockSide::Down)).unwrap();

        assert!(moved.changed);
        let (a_rect, b_rect, d_rect) = (
            rect_of(&app, 0, a),
            rect_of(&app, 0, b),
            rect_of(&app, 0, d),
        );
        assert_eq!(b_rect.width, AREA.width, "the old column of a is gone");
        assert!(b_rect.y < d_rect.y && d_rect.y < a_rect.y);
        app.state.workspaces[0].assert_invariants_for_test();
    }

    #[test]
    fn cross_tab_dock_places_the_pane_on_each_side() {
        for side in SIDES {
            let (mut app, [a, b, c]) = app_with_two_tabs();
            let terminal = app.state.workspaces[0].tabs[0]
                .terminal_id(b)
                .unwrap()
                .clone();

            let moved = move_to(&mut app, b, 1, Some(c), Some(side)).unwrap();

            assert!(moved.changed, "{side:?}");
            assert_eq!(moved.closed_tab_id, None);
            let tabs = &app.state.workspaces[0].tabs;
            assert_eq!(tabs[0].layout.pane_ids(), vec![a]);
            assert_eq!(tabs[1].terminal_id(b), Some(&terminal));
            assert_on_side(rect_of(&app, 1, b), rect_of(&app, 1, c), side);
            app.state.workspaces[0].assert_invariants_for_test();
        }
    }

    #[test]
    fn legacy_split_still_puts_the_moved_pane_second() {
        let (mut app, [_, b, c]) = app_with_two_tabs();
        let moved = move_to(&mut app, b, 1, Some(c), None).unwrap();
        assert!(moved.changed);
        assert_on_side(
            rect_of(&app, 1, b),
            rect_of(&app, 1, c),
            PaneDockSide::Right,
        );
    }

    #[test]
    fn moving_the_last_pane_out_of_a_tab_closes_that_tab() {
        let (mut app, [a, _, c]) = app_with_two_tabs();
        let closing_tab = app.public_tab_id(0, 1).unwrap();

        let moved = move_to(&mut app, c, 0, Some(a), Some(PaneDockSide::Up)).unwrap();

        assert!(moved.changed);
        assert_eq!(moved.closed_tab_id, Some(closing_tab));
        assert_eq!(app.state.workspaces[0].tabs.len(), 1);
        assert_eq!(app.state.workspaces[0].tabs[0].layout.pane_count(), 3);
        assert_on_side(rect_of(&app, 0, c), rect_of(&app, 0, a), PaneDockSide::Up);
        app.state.workspaces[0].assert_invariants_for_test();
    }

    #[test]
    fn dropping_a_pane_on_itself_changes_nothing() {
        let (mut app, [_, b, _]) = app_with_two_tabs();
        let before = layout_rects(&app);

        let moved = move_to(&mut app, b, 0, Some(b), Some(PaneDockSide::Left)).unwrap();

        assert!(!moved.changed);
        assert_eq!(moved.reason, Some(PaneMoveReason::SamePane));
        assert_eq!(layout_rects(&app), before);
    }

    #[test]
    fn same_tab_move_without_a_target_pane_is_still_a_same_tab_noop() {
        let (mut app, [_, b, _]) = app_with_two_tabs();
        let before = layout_rects(&app);

        let moved = move_to(&mut app, b, 0, None, Some(PaneDockSide::Left)).unwrap();

        assert!(!moved.changed);
        assert_eq!(moved.reason, Some(PaneMoveReason::SameTab));
        assert_eq!(layout_rects(&app), before);
    }

    #[test]
    fn refused_same_tab_docks_leave_every_tab_untouched() {
        // A target in another tab, a target that does not exist, and a zoomed tab.
        for case in ["other-tab-target", "missing-target", "zoomed"] {
            let (mut app, [a, b, c]) = app_with_two_tabs();
            if case == "zoomed" {
                app.state.workspaces[0].tabs[0].zoomed = true;
            }
            let before = layout_rects(&app);
            let focus_before = app.state.workspaces[0].tabs[0].layout.focused();

            let result = match case {
                "other-tab-target" => move_to(&mut app, b, 0, Some(c), Some(PaneDockSide::Left)),
                "missing-target" => {
                    let params = PaneMoveParams {
                        pane_id: app.public_pane_id(0, b).unwrap(),
                        destination: PaneMoveDestination::Tab {
                            tab_id: app.public_tab_id(0, 0).unwrap(),
                            target_pane_id: Some("no-such-pane".into()),
                            split: SplitDirection::Right,
                            side: Some(PaneDockSide::Left),
                            ratio: None,
                        },
                        focus: true,
                    };
                    let response = app.handle_pane_move("req".into(), params);
                    Err(serde_json::from_str::<ErrorResponse>(&response).expect("error response"))
                }
                _ => move_to(&mut app, b, 0, Some(a), Some(PaneDockSide::Left)),
            };

            match case {
                "zoomed" => {
                    let unchanged = result.unwrap();
                    assert!(!unchanged.changed);
                    assert_eq!(unchanged.reason, Some(PaneMoveReason::ZoomedTab));
                }
                _ => assert_eq!(result.unwrap_err().error.code, "target_pane_not_found"),
            }
            assert_eq!(layout_rects(&app), before, "{case}");
            assert_eq!(
                app.state.workspaces[0].tabs.len(),
                2,
                "{case}: no stray tab"
            );
            assert_eq!(
                app.state.workspaces[0].tabs[0].layout.focused(),
                focus_before
            );
            app.state.workspaces[0].assert_invariants_for_test();
        }
    }

    #[test]
    fn dock_side_round_trips_and_old_requests_still_parse() {
        let old: PaneMoveDestination =
            serde_json::from_str(r#"{"type":"tab","tab_id":"t","split":"down"}"#).unwrap();
        assert_eq!(
            old,
            PaneMoveDestination::Tab {
                tab_id: "t".into(),
                target_pane_id: None,
                split: SplitDirection::Down,
                side: None,
                ratio: None,
            }
        );
        let new: PaneMoveDestination =
            serde_json::from_str(r#"{"type":"tab","tab_id":"t","side":"up"}"#).unwrap();
        assert_eq!(
            new,
            PaneMoveDestination::Tab {
                tab_id: "t".into(),
                target_pane_id: None,
                split: SplitDirection::Right,
                side: Some(PaneDockSide::Up),
                ratio: None,
            }
        );
    }
}
