use super::*;
use crate::api::schema::{Method, ProfileInfo, ResponseResult, SplitDirection};
use crate::input::{KeybindAction, KeybindMatch};

fn shell_state() -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state
}

fn profile(name: &str, command: &str, available: bool, is_default: bool) -> ProfileInfo {
    ProfileInfo {
        name: name.into(),
        command: command.into(),
        args: Vec::new(),
        cwd: None,
        available,
        is_default,
    }
}

fn profile_list() -> ResponseResult {
    ResponseResult::ProfileList {
        profiles: vec![
            profile("zsh", "/usr/bin/zsh", true, true),
            profile("fish", "/usr/bin/fish", true, false),
            profile("nu", "/opt/missing/nu", false, false),
        ],
    }
}

fn frame_text(state: &mut ClientShellState) -> String {
    let frame = state.compose(106, 30).expect("frame");
    frame_rows(&frame).join("\n")
}

fn open_profile_picker(state: &mut ClientShellState, action: KeybindAction) {
    let mut prepare = ClientShellInput::default();
    state.record_binding(KeybindMatch::Action(action), &mut prepare);
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("profile picker should ask the endpoint for its profiles");
    };
    assert!(matches!(&request.method, Method::ProfileList(_)));
    let request_id = request.id.clone();
    assert!(
        state
            .handle_endpoint_result("boot-1", &request_id, Ok(profile_list()))
            .0
    );
    assert!(matches!(state.overlay, Some(ClientShellOverlay::Picker(_))));
}

fn picker(state: &ClientShellState) -> &ClientPickerOverlay {
    match state.overlay.as_ref() {
        Some(ClientShellOverlay::Picker(picker)) => picker,
        other => panic!("expected picker overlay, got {other:?}"),
    }
}

#[test]
fn default_prefix_bindings_open_the_pickers_and_the_palette() {
    for (bytes, expect_request) in [
        (&b"\x02V"[..], true),
        (&b"\x02C"[..], true),
        (&b"\x02a"[..], false),
    ] {
        let mut state = shell_state();
        let outcome = state.handle_input_bytes(bytes);
        if expect_request {
            let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
                panic!(
                    "{bytes:?} should request profile.list: {:?}",
                    outcome.actions
                );
            };
            assert!(matches!(&request.method, Method::ProfileList(_)));
        } else {
            assert!(outcome.actions.is_empty());
            assert_eq!(picker(&state).title, "command palette");
        }
    }
}

#[test]
fn profile_picker_splits_with_the_chosen_profile_from_the_keyboard() {
    let mut state = shell_state();
    open_profile_picker(&mut state, KeybindAction::NewPaneWithProfile);
    let text = frame_text(&mut state);
    assert!(text.contains("new pane with profile"), "{text}");
    assert!(text.contains("zsh (default)"), "{text}");
    assert!(text.contains("/usr/bin/fish"), "{text}");

    // The default profile starts selected; Down moves to the next one.
    assert_eq!(picker(&state).selected_index(), Some(0));
    state.handle_input_bytes(b"\x1b[B");
    assert_eq!(picker(&state).selected_index(), Some(1));

    let outcome = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!("accepting a profile should split: {:?}", outcome.actions);
    };
    assert!(matches!(
        &request.method,
        Method::PaneSplit(params)
            if params.profile.as_deref() == Some("fish")
                && params.target_pane_id.as_deref() == Some("pane_1")
                && params.direction == SplitDirection::Right
                && params.focus
    ));
    assert!(state.overlay.is_none());
}

#[test]
fn profile_picker_filters_by_typing_and_opens_a_tab() {
    let mut state = shell_state();
    open_profile_picker(&mut state, KeybindAction::NewTabWithProfile);
    state.handle_input_bytes(b"fi");
    assert_eq!(picker(&state).filtered_indices(), vec![1]);
    let text = frame_text(&mut state);
    assert!(text.contains("fish"), "{text}");
    assert!(!text.contains("zsh (default)"), "{text}");

    let outcome = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!(
            "accepting a profile should create a tab: {:?}",
            outcome.actions
        );
    };
    assert!(matches!(
        &request.method,
        Method::TabCreate(params)
            if params.profile.as_deref() == Some("fish")
                && params.workspace_id.as_deref() == Some("ws_1")
    ));
}

#[test]
fn missing_program_is_greyed_out_marked_not_found_and_cannot_launch() {
    let mut state = shell_state();
    open_profile_picker(&mut state, KeybindAction::NewPaneWithProfile);
    let frame = state.compose(106, 30).expect("picker frame");
    let rows = frame_rows(&frame);
    let missing_row = rows
        .iter()
        .position(|row| row.contains(" nu "))
        .expect("missing profile stays listed");
    assert!(
        rows[missing_row].contains("not found"),
        "{}",
        rows[missing_row]
    );

    // Greyed out: the name uses the muted colour, unlike an available profile.
    let palette = state.config.palette.clone();
    let cell_fg = |needle: &str, row: usize| {
        let column = rows[row].find(needle).expect("needle in row");
        let column = rows[row][..column].chars().count();
        frame.cells[row * frame.width as usize + column].fg
    };
    let available_row = rows
        .iter()
        .position(|row| row.contains(" fish "))
        .expect("available profile");
    assert_ne!(cell_fg("nu", missing_row), cell_fg("fish", available_row));
    let _ = palette;

    // Keyboard: selecting it and pressing Enter launches nothing.
    state.handle_input_bytes(b"\x1b[B");
    state.handle_input_bytes(b"\x1b[B");
    assert_eq!(picker(&state).selected_index(), Some(2));
    let outcome = state.handle_input_bytes(b"\r");
    assert!(outcome.actions.is_empty(), "{:?}", outcome.actions);
    assert!(matches!(state.overlay, Some(ClientShellOverlay::Picker(_))));

    // Mouse: clicking it launches nothing either.
    state.compose(106, 30).expect("picker frame");
    let (rect, _) = *state
        .hits
        .picker_rows
        .iter()
        .find(|(_, index)| *index == 2)
        .expect("row hit");
    let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 2,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(outcome.actions.is_empty(), "{:?}", outcome.actions);
    assert!(matches!(state.overlay, Some(ClientShellOverlay::Picker(_))));
}

#[test]
fn profile_picker_works_with_the_mouse() {
    let mut state = shell_state();
    open_profile_picker(&mut state, KeybindAction::NewPaneWithProfile);
    state.compose(106, 30).expect("picker frame");
    let (rect, _) = *state
        .hits
        .picker_rows
        .iter()
        .find(|(_, index)| *index == 1)
        .expect("row hit");

    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: rect.x + 2,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert_eq!(picker(&state).selected_index(), Some(1));

    let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 2,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!("clicking a profile should split: {:?}", outcome.actions);
    };
    assert!(matches!(
        &request.method,
        Method::PaneSplit(params) if params.profile.as_deref() == Some("fish")
    ));

    // A click outside the picker closes it without launching.
    open_profile_picker(&mut state, KeybindAction::NewPaneWithProfile);
    state.compose(106, 30).expect("picker frame");
    let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: 29,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(outcome.actions.is_empty());
    assert!(state.overlay.is_none());
}

#[test]
fn escape_closes_the_picker_and_an_empty_profile_list_reports_instead() {
    let mut state = shell_state();
    open_profile_picker(&mut state, KeybindAction::NewPaneWithProfile);
    let outcome = state.handle_input_bytes(b"\x1b");
    assert!(outcome.actions.is_empty());
    assert!(state.overlay.is_none());

    let mut prepare = ClientShellInput::default();
    state.record_binding(
        KeybindMatch::Action(KeybindAction::NewTabWithProfile),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("expected profile.list");
    };
    let request_id = request.id.clone();
    state.handle_endpoint_result(
        "boot-1",
        &request_id,
        Ok(ResponseResult::ProfileList {
            profiles: Vec::new(),
        }),
    );
    assert!(state.overlay.is_none());
    assert!(state
        .endpoint_error
        .as_deref()
        .is_some_and(|error| error.contains("liska profiles detect")));
}

#[test]
fn right_click_menus_offer_profile_pickers_and_the_palette() {
    let mut state = shell_state();
    state.compose(106, 20).expect("composed frame");
    let pane = state.hits.panes[0].rect;
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: pane.x + 1,
        row: pane.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let items = match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => menu.items(),
        _ => panic!("pane context menu"),
    };
    let split_index = items
        .iter()
        .position(|item| item.action == ClientContextMenuAction::SplitWithProfile)
        .expect("split with profile item");
    let palette_index = items
        .iter()
        .position(|item| item.action == ClientContextMenuAction::CommandPalette)
        .expect("command palette item");

    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(split_index, &mut outcome);
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!("split with profile should request profile.list");
    };
    let request_id = request.id.clone();
    state.handle_endpoint_result("boot-1", &request_id, Ok(profile_list()));
    let accept = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &accept.actions[..] else {
        panic!("accepting should split");
    };
    assert!(matches!(
        &request.method,
        Method::PaneSplit(params)
            if params.profile.as_deref() == Some("zsh")
                && params.target_pane_id.as_deref() == Some("pane_1")
                && params.workspace_id.as_deref() == Some("ws_1")
    ));

    state.open_pane_context_menu("pane_1".into(), 2, 2);
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(palette_index, &mut outcome);
    assert_eq!(picker(&state).title, "command palette");

    state.open_tab_context_menu("tab_1".into(), 2, 0);
    let tab_index = match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => menu
            .items()
            .iter()
            .position(|item| item.action == ClientContextMenuAction::NewTabWithProfile)
            .expect("new tab with profile item"),
        _ => panic!("tab context menu"),
    };
    let mut outcome = ClientShellInput::default();
    state.activate_context_menu_item(tab_index, &mut outcome);
    assert!(outcome.actions.iter().any(|action| matches!(
        action,
        ClientShellAction::Endpoint { request, .. } if matches!(&request.method, Method::ProfileList(_))
    )));
}

#[test]
fn palette_lists_every_registry_action_with_its_binding() {
    let mut state = shell_state();
    state.open_command_palette();
    let labels: Vec<(String, String)> = picker(&state)
        .items
        .iter()
        .map(|item| (item.label.clone(), item.detail.clone()))
        .collect();

    // Every action of the registry that has a name is listed exactly once.
    let registry = crate::input::action_bindings(&state.config.keybinds.keybinds);
    let expected: Vec<&str> = registry
        .iter()
        .filter_map(|(_, action)| crate::client::shell::palette_entries::action_label(*action))
        .collect();
    assert_eq!(labels.len(), expected.len());
    for label in expected {
        assert_eq!(
            labels.iter().filter(|(found, _)| found == label).count(),
            1,
            "{label}"
        );
    }
    // The palette does not list itself.
    assert!(registry
        .iter()
        .any(|(_, action)| *action == KeybindAction::CommandPalette));
    assert!(!labels.iter().any(|(label, _)| label.contains("palette")));

    let binding = |label: &str| {
        labels
            .iter()
            .find(|(found, _)| found == label)
            .map(|(_, binding)| binding.clone())
            .unwrap_or_else(|| panic!("missing palette entry {label}"))
    };
    assert_eq!(binding("Split right"), "ctrl+b v");
    assert_eq!(binding("New tab"), "ctrl+b c");
    assert_eq!(binding("Split with profile…"), "ctrl+b shift+v");
    // Unbound actions are listed too, without a binding.
    assert_eq!(binding("Clear pane"), "");

    let text = frame_text(&mut state);
    assert!(text.contains("command palette"), "{text}");
    assert!(
        text.contains("ctrl+b ") && !text.contains("prefix+"),
        "{text}"
    );
}

#[test]
fn palette_filters_by_typing_and_runs_the_selected_action() {
    let mut state = shell_state();
    state.handle_input_bytes(b"\x02a");
    state.handle_input_bytes(b"split do");
    let filtered = picker(&state).filtered_indices();
    assert_eq!(filtered.len(), 1);
    assert_eq!(picker(&state).items[filtered[0]].label, "Split down");

    let outcome = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!("palette should run the action: {:?}", outcome.actions);
    };
    assert!(matches!(
        &request.method,
        Method::PaneSplit(params)
            if params.direction == SplitDirection::Down && params.profile.is_none()
    ));
    assert!(state.overlay.is_none());

    // Client-side actions run too: "Key bindings help" opens the help overlay.
    state.handle_input_bytes(b"\x02a");
    state.handle_input_bytes(b"bindings help");
    state.handle_input_bytes(b"\r");
    assert!(matches!(state.overlay, Some(ClientShellOverlay::Help(_))));
}

#[test]
fn palette_runs_a_clicked_row_and_shows_no_matches() {
    let mut state = shell_state();
    state.open_command_palette();
    state.handle_input_bytes(b"zoom");
    state.compose(106, 30).expect("palette frame");
    let (rect, _) = state.hits.picker_rows[0];
    let outcome = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: rect.x + 2,
        row: rect.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!(
            "clicking a palette row should run it: {:?}",
            outcome.actions
        );
    };
    assert!(matches!(&request.method, Method::PaneZoom(_)));

    state.open_command_palette();
    state.handle_input_bytes(b"qqqqzz");
    assert!(picker(&state).filtered_indices().is_empty());
    let text = frame_text(&mut state);
    assert!(text.contains("no matches"), "{text}");
    let outcome = state.handle_input_bytes(b"\r");
    assert!(outcome.actions.is_empty());
}

#[test]
fn registered_palette_entries_run_their_handler() {
    fn mark(state: &mut ClientShellState, outcome: &mut ClientShellInput) {
        state.set_endpoint_error("registered entry ran");
        outcome.repaint = true;
    }
    let entry = crate::client::shell::palette_entries::PaletteEntry::run("Open files here", mark);
    let mut state = shell_state();
    state.overlay = Some(ClientShellOverlay::Picker(ClientPickerOverlay {
        title: "command palette",
        placeholder: "",
        profile_target: None,
        items: vec![crate::client::shell::picker::ClientPickerItem {
            label: entry.label,
            detail: entry.binding,
            enabled: true,
            action: entry.action,
        }],
        selected: 0,
        query: TextEditor::default(),
    }));
    state.handle_input_bytes(b"\r");
    assert_eq!(
        state.endpoint_error.as_deref(),
        Some("registered entry ran")
    );
    assert!(state.overlay.is_none());
}

#[test]
fn palette_starts_with_everyday_actions_and_ends_with_risky_ones() {
    let mut state = shell_state();
    let labels = |state: &ClientShellState| -> Vec<String> {
        picker(state)
            .items
            .iter()
            .map(|item| item.label.clone())
            .collect()
    };
    state.handle_input_bytes(b"\x02a");
    let first = labels(&state);
    assert_eq!(first[0], "Open files here");
    let risky = [
        "Clear pane",
        "Close pane",
        "Close tab",
        "Close workspace",
        "Delete worktree checkout…",
    ];
    assert_eq!(first[first.len() - risky.len()..], risky);

    // What was run from it comes first the next time, unless it is risky.
    state.handle_input_bytes(b"zoom\r");
    state.handle_input_bytes(b"\x02a");
    state.handle_input_bytes(b"clear pane\r");
    state.handle_input_bytes(b"\x02a");
    let next = labels(&state);
    assert_eq!(next[..2], ["Zoom pane", "Open files here"]);
    assert_eq!(next.len(), first.len());
    assert_eq!(next[next.len() - risky.len()..], risky);
}

#[test]
fn a_list_of_one_is_drawn_too() {
    let mut state = shell_state();
    state.open_profile_picker(
        ClientProfileTarget::NewTab { workspace_id: None },
        &[profile("only one", "/bin/sh", true, true)],
    );
    let text = frame_text(&mut state);
    assert!(text.contains("only one (default)"), "{text}");
    assert!(text.contains("╭─ new tab with profile ─"), "{text}");
}
