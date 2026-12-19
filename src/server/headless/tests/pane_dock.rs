use super::*;
use crate::api::schema::{
    Method, PaneDockSide, PaneMoveDestination, PaneMoveParams, PaneMoveResult, ResponseResult,
    SplitDirection, SuccessResponse,
};

/// Workspace 0: tab 0 holds `a | b`, tab 1 holds `c`.
fn dock_server() -> (HeadlessServer, [crate::layout::PaneId; 3]) {
    let mut server = test_headless_server();
    let mut workspace = crate::workspace::Workspace::test_new("dock");
    let a = workspace.tabs[0].root_pane;
    let b = workspace.test_split(ratatui::layout::Direction::Horizontal);
    let other = workspace.test_add_tab(Some("other"));
    let c = workspace.tabs[other].root_pane;
    workspace.switch_tab(0);
    server.app.state.workspaces = vec![workspace];
    server.app.state.ensure_test_terminals();
    server.app.state.active = Some(0);
    server.app.state.selected = 0;
    server.app.state.mode = crate::app::Mode::Terminal;
    (server, [a, b, c])
}

/// Sends `pane.move` the way an attached client's drop does.
async fn shell_move(
    server: &mut HeadlessServer,
    client_id: u64,
    control: &std::sync::mpsc::Receiver<Vec<u8>>,
    params: PaneMoveParams,
) -> PaneMoveResult {
    let boot_id = server.client_shell_boot_id.clone();
    server.handle_server_event(ServerEvent::ClientShellEndpointRequest {
        client_id,
        boot_id,
        request: Box::new(api::schema::Request {
            id: "drop".into(),
            method: Method::PaneMove(params),
        }),
    });
    let ready = server
        .server_event_rx
        .recv()
        .await
        .expect("endpoint response ready");
    server.handle_server_event(ready);
    loop {
        let message = read_server_message(control.recv().expect("endpoint response"));
        if let ServerMessage::ClientShellEndpointResponseChunk { data, .. } = message {
            let response =
                serde_json::from_slice::<SuccessResponse>(&data).unwrap_or_else(|error| {
                    panic!(
                        "pane.move failed: {error}: {}",
                        String::from_utf8_lossy(&data)
                    )
                });
            let ResponseResult::PaneMove { move_result } = response.result else {
                panic!("expected a pane move result");
            };
            return move_result;
        }
    }
}

fn latest_pane_surface(
    receiver: &std::sync::mpsc::Receiver<Vec<u8>>,
) -> crate::protocol::PaneSurfaceFrame {
    let mut latest = None;
    while let Ok(bytes) = receiver.try_recv() {
        if let ServerMessage::PaneSurface(surface) = read_server_message(bytes) {
            latest = Some(surface);
        }
    }
    latest.expect("a pane surface was streamed")
}

fn tab_destination(
    server: &HeadlessServer,
    tab_idx: usize,
    target: Option<crate::layout::PaneId>,
    side: Option<PaneDockSide>,
) -> PaneMoveDestination {
    PaneMoveDestination::Tab {
        tab_id: server.app.public_tab_id(0, tab_idx).unwrap(),
        target_pane_id: target.map(|target| server.app.public_pane_id(0, target).unwrap()),
        split: SplitDirection::Right,
        side,
        ratio: None,
    }
}

#[tokio::test]
async fn shell_client_drop_redocks_a_pane_within_its_tab() {
    let (mut server, [a, b, _]) = dock_server();
    let terminal = server.app.state.workspaces[0].tabs[0]
        .terminal_id(b)
        .unwrap()
        .clone();
    server
        .app
        .state
        .terminals
        .get_mut(&terminal)
        .unwrap()
        .set_manual_label("build".into());
    let a_id = server.app.public_pane_id(0, a).unwrap();
    let b_id = server.app.public_pane_id(0, b).unwrap();
    let (control, render) = connect_test_shell(&mut server, 9, 80, 23);
    server.render_and_stream();

    let before = latest_pane_surface(&render);
    let pane = |surface: &crate::protocol::PaneSurfaceFrame, id: &str| {
        surface
            .panes
            .iter()
            .find(|pane| pane.pane_id == id)
            .unwrap_or_else(|| panic!("pane {id} is on the surface"))
            .clone()
    };
    let (a_before, b_before) = (pane(&before, &a_id), pane(&before, &b_id));
    assert!(a_before.rect.x < b_before.rect.x);
    // The name in the frame is the drag handle, for every pane.
    assert_eq!(
        b_before.title_rect,
        Some(crate::protocol::SurfaceRect {
            x: b_before.rect.x + 3,
            y: b_before.rect.y,
            width: 5,
            height: 1,
        })
    );
    let unnamed = a_before.title_rect.expect("named after its shell");
    assert_eq!(
        (unnamed.x, unnamed.y),
        (a_before.rect.x + 3, a_before.rect.y)
    );

    let destination = tab_destination(&server, 0, Some(a), Some(PaneDockSide::Left));
    let moved = shell_move(
        &mut server,
        9,
        &control,
        PaneMoveParams {
            pane_id: b_id.clone(),
            destination,
            focus: true,
        },
    )
    .await;

    assert!(moved.changed);
    assert_eq!(moved.pane.pane_id, b_id);
    assert_eq!(moved.pane.terminal_id, terminal.to_string());
    assert_eq!(moved.closed_tab_id, None);
    assert_eq!(server.app.state.workspaces[0].tabs.len(), 2);
    assert_eq!(
        server.app.state.workspaces[0].tabs[0].terminal_id(b),
        Some(&terminal)
    );
    server.render_and_stream();
    let after = latest_pane_surface(&render);
    assert!(pane(&after, &b_id).rect.x < pane(&after, &a_id).rect.x);
    assert!(pane(&after, &b_id).focused);
    server.app.state.workspaces[0].assert_invariants_for_test();
    shutdown_test_runtimes(&mut server);
}

#[tokio::test]
async fn shell_client_drop_on_a_tab_moves_only_that_clients_view() {
    let (mut server, [a, b, c]) = dock_server();
    let first_tab = server.app.public_tab_id(0, 0).unwrap();
    let second_tab = server.app.public_tab_id(0, 1).unwrap();
    let b_id = server.app.public_pane_id(0, b).unwrap();
    let (control, _render) = connect_test_shell(&mut server, 9, 80, 23);
    let (_other_control, _other_render) = connect_test_shell(&mut server, 10, 80, 23);
    assert_eq!(server.shell_tab_id_for_client(10), Some(first_tab.clone()));

    let destination = tab_destination(&server, 1, None, None);
    let moved = shell_move(
        &mut server,
        9,
        &control,
        PaneMoveParams {
            pane_id: b_id,
            destination,
            focus: true,
        },
    )
    .await;

    assert!(moved.changed);
    assert_eq!(moved.pane.tab_id, second_tab);
    let tabs = &server.app.state.workspaces[0].tabs;
    assert_eq!(tabs[0].layout.pane_ids(), vec![a]);
    assert_eq!(tabs[1].layout.pane_count(), 2);
    assert!(tabs[1].layout.pane_ids().contains(&c));
    assert_eq!(
        server.shell_tab_id_for_client(9),
        Some(second_tab),
        "the dragging client follows the pane"
    );
    assert_eq!(
        server.shell_tab_id_for_client(10),
        Some(first_tab),
        "the other client stays on its own tab"
    );
    shutdown_test_runtimes(&mut server);
}

#[tokio::test]
async fn shell_client_drop_of_the_last_pane_closes_the_emptied_tab() {
    let (mut server, [a, _, c]) = dock_server();
    let first_tab = server.app.public_tab_id(0, 0).unwrap();
    let second_tab = server.app.public_tab_id(0, 1).unwrap();
    let c_id = server.app.public_pane_id(0, c).unwrap();
    let (control, _render) = connect_test_shell(&mut server, 9, 80, 23);
    let (_other_control, _other_render) = connect_test_shell(&mut server, 10, 80, 23);
    assert!(server.focus_shell_client_on_tab(10, &second_tab));

    let destination = tab_destination(&server, 0, Some(a), Some(PaneDockSide::Down));
    let moved = shell_move(
        &mut server,
        9,
        &control,
        PaneMoveParams {
            pane_id: c_id,
            destination,
            focus: true,
        },
    )
    .await;

    assert!(moved.changed);
    assert_eq!(moved.closed_tab_id, Some(second_tab));
    assert_eq!(server.app.state.workspaces[0].tabs.len(), 1);
    assert_eq!(
        server.app.state.workspaces[0].tabs[0].layout.pane_count(),
        3
    );
    for client_id in [9, 10] {
        assert_eq!(
            server.shell_tab_id_for_client(client_id),
            Some(first_tab.clone()),
            "client {client_id} is moved off the closed tab"
        );
    }
    server.app.state.workspaces[0].assert_invariants_for_test();
    shutdown_test_runtimes(&mut server);
}
