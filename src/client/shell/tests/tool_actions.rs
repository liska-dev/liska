use super::*;
use crate::api::schema::{Method, SplitDirection, ToolName};
use crate::input::TerminalKey;

fn shell() -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state
}

fn tool_start(outcome: &ClientShellInput) -> &crate::api::schema::ToolStartParams {
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!("expected one endpoint request");
    };
    let Method::ToolStart(params) = &request.method else {
        panic!("expected tool.start, got {:?}", request.method);
    };
    params
}

#[test]
fn pane_right_click_menu_opens_files_and_git_from_the_clicked_pane() {
    for (label, action, tool) in [
        (
            "Open files here",
            ClientContextMenuAction::OpenFiles,
            ToolName::Files,
        ),
        (
            "Open git here",
            ClientContextMenuAction::OpenGit,
            ToolName::Git,
        ),
    ] {
        let mut state = shell();
        state.compose(106, 20).expect("composed frame");
        let pane = state.hits.panes[0].rect;
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: pane.x + 1,
            row: pane.y,
            modifiers: KeyModifiers::empty(),
        })]);
        state.compose(106, 20).expect("pane context menu");
        let index = match state.overlay.as_ref() {
            Some(ClientShellOverlay::ContextMenu(menu)) => menu
                .items()
                .iter()
                .position(|item| item.action == action && item.label == label)
                .unwrap_or_else(|| panic!("no `{label}` item")),
            _ => panic!("pane context menu"),
        };
        let row = state.hits.context_menu_rows[index].0;
        let outcome =
            state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: row.x + 1,
                row: row.y,
                modifiers: KeyModifiers::empty(),
            })]);

        let params = tool_start(&outcome);
        assert_eq!(params.tool, tool);
        assert_eq!(params.from_pane_id.as_deref(), Some("pane_1"));
        assert_eq!(params.direction, SplitDirection::Right);
        // No path: the server uses the clicked pane's current folder.
        assert_eq!(params.path, None);
        assert!(params.focus);
    }
}

#[test]
fn open_files_is_bound_to_prefix_f_and_open_git_is_unbound_but_bindable() {
    let mut state = shell();
    let outcome = state.handle_raw_events(vec![
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('f'), KeyModifiers::empty())),
    ]);
    let params = tool_start(&outcome);
    assert_eq!(params.tool, ToolName::Files);
    assert_eq!(params.from_pane_id.as_deref(), Some("pane_1"));

    let config: Config = toml::from_str("[keys]\nopen_git = \"prefix+y\"\n").unwrap();
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let outcome = state.handle_raw_events(vec![
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('y'), KeyModifiers::empty())),
    ]);
    assert_eq!(tool_start(&outcome).tool, ToolName::Git);
}

#[test]
fn files_opened_beside_a_server_say_they_show_this_computer_and_open_all_the_same() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let mut on_server = snapshot();
    on_server.panes[0].ssh_host = Some("web1".into());
    state.set_snapshot(Box::new(on_server));
    state.set_pane_surface(surface());
    let outcome = state.handle_raw_events(vec![
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('f'), KeyModifiers::empty())),
    ]);
    assert_eq!(tool_start(&outcome).tool, ToolName::Files, "it opens here");
    let notice = state.visible_endpoint_notice.as_ref().expect("a note");
    assert_eq!(notice.title, "Not on web1");
    assert_eq!(notice.body, "Files and git show this computer, not web1.");
    assert_eq!(notice.key.kind, ClientEndpointNoticeKind::Info);

    // A pane on this computer opens them without a word.
    let mut state = shell();
    state.handle_raw_events(vec![
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        RawInputEvent::Key(TerminalKey::new(KeyCode::Char('f'), KeyModifiers::empty())),
    ]);
    assert!(state.visible_endpoint_notice.is_none());
}
