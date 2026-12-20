//! The sidebar's cards (SPEC 6.7): what they show, where they are clicked.
use super::*;
use crate::api::schema::Method;

const ROWS: u16 = 30;

fn workspace(id: &str, label: &str, branch: Option<&str>) -> ClientShellWorkspace {
    ClientShellWorkspace {
        workspace_id: id.into(),
        label: label.into(),
        branch: branch.map(Into::into),
        focused: false,
        ..snapshot().workspaces[0].clone()
    }
}

fn agent(pane: &str, name: &str, status: AgentStatus) -> ClientShellAgent {
    let workspace = pane.split(':').next().unwrap();
    ClientShellAgent {
        pane_id: pane.into(),
        workspace_id: workspace.into(),
        tab_id: format!("{workspace}:t1"),
        name: None,
        display_agent: None,
        agent: Some(name.into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: status,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: false,
    }
}

/// Four workspaces: two agents at work, one that asks, a quiet one, and one
/// whose name leaves no room for its branch.
fn busy() -> ClientShellSnapshot {
    let mut den = workspace("ws_1", "den", Some("main"));
    (den.focused, den.agent_status) = (true, AgentStatus::Working);
    let mut burrow = workspace("ws_2", "burrow", Some("dev"));
    burrow.agent_status = AgentStatus::Blocked;
    let mut long = workspace("ws_4", "a-rather-long-name", Some("main"));
    long.git_ahead_behind = Some((2, 0));
    let mut codex = agent("ws_2:p1", "codex", AgentStatus::Blocked);
    codex.title = Some("fix the login page".into());
    ClientShellSnapshot {
        workspaces: vec![den, burrow, workspace("ws_3", "attic", Some("main")), long],
        agents: vec![
            agent("ws_1:p1", "claude", AgentStatus::Working),
            agent("ws_1:p2", "codex", AgentStatus::Idle),
            codex,
        ],
        ..snapshot()
    }
}

fn shell(projected: ClientShellSnapshot, config: &Config) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
}

fn width(columns: u16) -> Config {
    let mut config = Config::default();
    config.ui.sidebar_width = columns;
    config
}

/// The text of the sidebar.
fn side(state: &mut ClientShellState, rows: u16) -> Vec<String> {
    let columns = usize::from(state.sidebar_width);
    frame_rows(&state.compose(120, rows).unwrap())
        .iter()
        .map(|row| row.chars().take(columns).collect())
        .collect()
}

fn mouse(state: &mut ClientShellState, kind: MouseEventKind, at: (u16, u16)) -> ClientShellInput {
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind,
        column: at.0,
        row: at.1,
        modifiers: KeyModifiers::empty(),
    })])
}

/// Press and release, and the one request that came of it.
fn click(state: &mut ClientShellState, at: (u16, u16)) -> Option<Method> {
    let mut actions = mouse(state, MouseEventKind::Down(MouseButton::Left), at).actions;
    actions.extend(mouse(state, MouseEventKind::Up(MouseButton::Left), at).actions);
    assert!(actions.len() < 2, "{actions:?}");
    actions.into_iter().find_map(|action| match action {
        ClientShellAction::Endpoint { request, .. } => Some(request.method),
        _ => None,
    })
}

fn pane_of(method: Option<Method>) -> String {
    match method {
        Some(Method::PaneFocus(target)) => target.pane_id,
        other => panic!("expected a pane to be focused, got {other:?}"),
    }
}

fn card(state: &ClientShellState, id: &str) -> Rect {
    state
        .hits
        .workspaces
        .iter()
        .find(|hit| hit.workspace_id == id)
        .unwrap_or_else(|| panic!("no card of {id} in view"))
        .rect
}

#[test]
fn every_workspace_is_a_card_with_its_agents_inside() {
    let mut state = shell(busy(), &Config::default());
    let side = side(&mut state, 18);
    let expected = [
        " workspaces ● 1 needs you ",
        "╭─ den ─────────── main ─╮",
        "│ ● claude       working │",
        "│ ○ codex           idle │",
        "╰────────────────────────╯",
        "╭─ burrow ───────── dev ─╮",
        "│ ● codex      needs you │",
        "│   fix the login page   │",
        "╰────────────────────────╯",
        "╭─ attic ───────── main ─╮",
        "╰────────────────────────╯",
        "╭─ a-rather-long-name ───╮",
        "╰───────────── main ↑2 ──╯",
        "                          ",
        "                          ",
        "                          ",
        "                          ",
        " + new          menu  «   ",
    ];
    for (shown, expected) in side.iter().zip(expected) {
        // Of a frame's line only its ends and what is written in it matter.
        let text = |row: &str| row.replace('─', " ").split_whitespace().collect::<String>();
        assert_eq!(text(shown), text(expected), "{side:#?}");
    }
    for row in &side[1..13] {
        let (first, last) = (row.chars().next(), row.chars().last());
        assert!(
            matches!(
                (first, last),
                (Some('╭'), Some('╮')) | (Some('│'), Some('│')) | (Some('╰'), Some('╯'))
            ),
            "{side:#?}"
        );
    }
}

#[test]
fn orange_is_the_active_card_and_red_the_one_that_needs_the_user() {
    let look = |projected| {
        let mut state = shell(projected, &Config::default());
        let buffer = state.compose(120, ROWS).unwrap().to_ratatui_buffer();
        let buffer = buffer.unwrap();
        let cards = ["ws_1", "ws_2", "ws_3"].map(|id| {
            let card = card(&state, id);
            let name = &buffer[(card.x + 3, card.y)];
            (
                buffer[(card.x, card.y)].fg,
                name.fg,
                name.modifier.contains(Modifier::BOLD),
            )
        });
        (cards, state.config.palette.clone())
    };
    let (cards, p) = look(busy());
    assert_eq!(cards[0], (p.accent, p.accent, true));
    assert_eq!(cards[1], (p.red, p.subtext0, false));
    assert_eq!(cards[2], (p.border, p.subtext0, false));

    // Both at once: the frame says who waits, the name where the keys go.
    let mut both = busy();
    both.workspaces[0].agent_status = AgentStatus::Blocked;
    both.agents[0].agent_status = AgentStatus::Blocked;
    assert_eq!(look(both).0[0], (p.red, p.accent, true));
}

#[test]
fn a_state_is_a_word_at_every_width() {
    for columns in [18, 22, 26, 36] {
        let mut state = shell(busy(), &width(columns));
        let side = side(&mut state, ROWS);
        let text = side.join("\n");
        for word in ["claude", "codex", "working", "idle", "needs you", "1 needs"] {
            assert!(text.contains(word), "{columns}: {word}\n{text}");
        }
        assert_eq!(side[0].contains("workspaces"), columns > 24, "{text}");
        // Nothing is written over a frame.
        let bottom = card(&state, "ws_4").bottom() as usize;
        for row in &side[1..bottom] {
            assert!("╭│╰".contains(row.chars().next().unwrap()), "{text}");
            assert!("╮│╯".contains(row.chars().last().unwrap()), "{text}");
        }
    }
}

#[test]
fn an_agent_has_a_second_line_only_for_what_tells_it_apart() {
    let height = |agents: Vec<ClientShellAgent>| {
        let mut state = shell(ClientShellSnapshot { agents, ..busy() }, &Config::default());
        let text = side(&mut state, ROWS).join("\n");
        (card(&state, "ws_1").height, text)
    };
    let one = agent("ws_1:p1", "claude", AgentStatus::Idle);
    let other = agent("ws_1:p2", "codex", AgentStatus::Idle);
    let twin = agent("ws_1:p3", "claude", AgentStatus::Idle);
    assert_eq!(height(vec![]).0, 2);
    assert_eq!(height(vec![one.clone(), other.clone()]).0, 4);
    let (rows, text) = height(vec![one, other, twin]);
    assert_eq!(rows, 7, "{text}");
    assert!(text.contains("pane 1") && text.contains("pane 3"), "{text}");
    assert!(!text.contains("pane 2"), "{text}");
}

#[test]
fn a_click_on_an_agent_goes_to_it_and_elsewhere_to_its_workspace() {
    let mut state = shell(busy(), &Config::default());
    state.compose(120, ROWS).unwrap();
    let burrow = card(&state, "ws_2");
    // Its name, its state, its title; then the frame around them.
    for at in [(3, 1), (20, 1), (8, 2)] {
        let pane = pane_of(click(&mut state, (burrow.x + at.0, burrow.y + at.1)));
        assert_eq!(pane, "ws_2:p1");
    }
    for at in [(4, 0), (0, 1), (12, 3)] {
        let method = click(&mut state, (burrow.x + at.0, burrow.y + at.1));
        assert!(
            matches!(&method, Some(Method::WorkspaceFocus(target)) if target.workspace_id == "ws_2"),
            "{at:?}: {method:?}"
        );
    }
}

#[test]
fn the_top_line_counts_who_waits_and_leads_there_also_out_of_view() {
    let mut projected = busy();
    for number in 5..20 {
        let id = format!("ws_{number}");
        projected.workspaces.push(workspace(&id, &id, None));
    }
    projected.workspaces.last_mut().unwrap().agent_status = AgentStatus::Blocked;
    projected
        .agents
        .push(agent("ws_19:p1", "gemini", AgentStatus::Blocked));
    let mut state = shell(projected.clone(), &Config::default());
    let text = side(&mut state, 16).join("\n");
    assert!(
        text.contains("● 2 need you") && !text.contains("gemini"),
        "{text}"
    );
    let (line, _) = state.hits.waiting_agent.clone().unwrap();
    assert_eq!(pane_of(click(&mut state, (line.x, line.y))), "ws_2:p1");

    // From there to the next one, which comes into view.
    projected.revision += 1;
    projected.focused_pane_id = Some("ws_2:p1".into());
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(PaneSurfaceFrame {
        projection_revision: 2,
        ..surface()
    });
    state.compose(120, 16).unwrap();
    assert_eq!(pane_of(click(&mut state, (line.x, line.y))), "ws_19:p1");
    let text = side(&mut state, 16).join("\n");
    assert!(
        text.contains("● gemini") && text.contains("ws_19"),
        "{text}"
    );
}

fn with_worktrees() -> ClientShellSnapshot {
    let mut projected = busy();
    let mut tree = |index: usize, linked| {
        projected.workspaces[index].worktree = Some(ClientShellWorktree {
            key: "repo".into(),
            label: "repo".into(),
            is_linked_worktree: linked,
        });
    };
    tree(0, false);
    tree(1, true);
    tree(2, true);
    projected
}

#[test]
fn worktrees_stand_in_under_their_repository_and_fold_into_it() {
    let mut state = shell(with_worktrees(), &Config::default());
    let open = side(&mut state, ROWS);
    assert!(open[1].starts_with("╭─ ▾ den ─"), "{open:#?}");
    // A worktree without a name of its own is called by its branch.
    assert!(open[5].starts_with("  ╭─ dev ─"), "{open:#?}");
    let (parent, child) = (card(&state, "ws_1"), card(&state, "ws_2"));
    assert_eq!((child.x, child.right()), (parent.x + 2, parent.right()));

    // Beside the mark a press takes hold of the card; on it, it folds.
    mouse(
        &mut state,
        MouseEventKind::Down(MouseButton::Left),
        (parent.x + 2, parent.y),
    );
    assert!(state.workspace_press.is_some());
    mouse(
        &mut state,
        MouseEventKind::Up(MouseButton::Left),
        (parent.x + 2, parent.y),
    );
    assert!(click(&mut state, (parent.x + 3, parent.y)).is_none());
    let folded = side(&mut state, ROWS);
    assert!(folded[1].starts_with("╭─ ▸ den ─"), "{folded:#?}");
    assert!(folded[4].starts_with("╰─ ● needs you ─"), "{folded:#?}");
    assert!(!folded.join("\n").contains("dev"), "{folded:#?}");
}

#[test]
fn a_card_higher_than_the_sidebar_scrolls_by_lines() {
    let mut projected = snapshot();
    projected.agents = (1..=12)
        .map(|number| {
            let mut agent = agent(&format!("ws_1:p{number}"), "claude", AgentStatus::Idle);
            agent.display_agent = Some(format!("agent {number}"));
            agent
        })
        .collect();
    let mut state = shell(projected, &Config::default());
    let top = side(&mut state, 10).join("\n");
    assert!(
        top.contains("agent 7") && !top.contains("agent 8 "),
        "{top}"
    );
    let body = state.hits.workspace_body;
    mouse(&mut state, MouseEventKind::ScrollDown, (body.x, body.y));
    let down = side(&mut state, 10).join("\n");
    assert!(
        down.contains("agent 10") && !down.contains("agent 2 "),
        "{down}"
    );
    // What is clicked is what is seen.
    let (rect, _) = state.hits.agents[0].clone();
    assert_eq!(rect.y, body.y);
    assert_eq!(pane_of(click(&mut state, (rect.x, rect.y))), "ws_1:p3");

    // Going to an agent by key brings it into view.
    let mut input = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::FocusAgent(11)),
        &mut input,
    );
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::PreviousAgent),
        &mut input,
    );
    let end = side(&mut state, 10).join("\n");
    assert!(end.contains("agent 12"), "{end}");
}

#[test]
fn rows_from_the_config_are_drawn_inside_the_cards() {
    let config: Config = toml::from_str(
        r#"
[ui.sidebar.spaces]
rows = [["state_icon", "state_text"], ["branch"]]
[ui.sidebar.agents]
rows = [["agent", "state_text"]]
"#,
    )
    .unwrap();
    let mut state = shell(busy(), &config);
    let side = side(&mut state, ROWS);
    let den = card(&state, "ws_1");
    assert_eq!(den.height, 2 + 2 + 2, "{side:#?}");
    assert!(
        side[1].starts_with("╭─ den ─") && !side[1].contains("main"),
        "{side:#?}"
    );
    assert!(
        side[2].contains("● working") && side[3].contains("main"),
        "{side:#?}"
    );
    assert!(side[4].contains("claude · working"), "{side:#?}");
    let (rect, _) = state.hits.agents[1].clone();
    assert_eq!(pane_of(click(&mut state, (rect.x, rect.y))), "ws_1:p2");
}

#[test]
fn urgent_agents_come_first_in_their_card_when_sorted_by_urgency() {
    let mut projected = busy();
    projected.agents[1].agent_status = AgentStatus::Blocked;
    let order = |state: &mut ClientShellState| {
        state.compose(120, ROWS).unwrap();
        let hits = state.hits.agents.iter();
        hits.map(|(_, pane)| pane.clone()).collect::<Vec<_>>()
    };
    let mut state = shell(projected, &Config::default());
    assert_eq!(order(&mut state), ["ws_1:p1", "ws_1:p2", "ws_2:p1"]);
    state.toggle_agent_sort(&mut ClientShellInput::default());
    assert_eq!(order(&mut state), ["ws_1:p2", "ws_1:p1", "ws_2:p1"]);
}

#[test]
fn the_drop_line_never_hides_a_name() {
    let mut state = shell(busy(), &Config::default());
    state.compose(120, ROWS).unwrap();
    let (first, last) = (card(&state, "ws_1"), card(&state, "ws_4"));
    let grab = (last.x + 5, last.y);
    mouse(&mut state, MouseEventKind::Down(MouseButton::Left), grab);
    for target in ["ws_1", "ws_2", "ws_3"] {
        let row = card(&state, target).y;
        let over = (first.x + 5, row.saturating_sub(1));
        mouse(&mut state, MouseEventKind::Drag(MouseButton::Left), over);
        let side = side(&mut state, ROWS);
        let line = usize::from(row) - 1;
        assert!(side[line].chars().all(|c| c == '━'), "{target}: {side:#?}");
        let text = side.join("\n");
        for name in ["den", "burrow", "attic", "a-rather-long-name"] {
            assert!(text.contains(name), "{target}: {name}\n{text}");
        }
    }
}

#[test]
fn nothing_overlaps_in_a_small_window() {
    for rows in [2, 3, 5, 8, 24] {
        let mut state = shell(with_worktrees(), &Config::default());
        state.sidebar_narrow_open = true;
        state.compose(80, rows).unwrap();
        let hits = &state.hits;
        let body = hits.workspace_body;
        let inside = |outer: Rect, inner: Rect| outer.intersection(inner) == inner;
        for (index, hit) in hits.workspaces.iter().enumerate() {
            assert!(inside(body, hit.rect), "{rows}: {:?} in {body:?}", hit.rect);
            for other in &hits.workspaces[index + 1..] {
                assert!(hit.rect.intersection(other.rect).is_empty(), "{rows}");
            }
        }
        for (rect, pane) in &hits.agents {
            let card = card(&state, pane.split(':').next().unwrap());
            assert!(inside(card, *rect), "{rows}: {rect:?} in {card:?}");
        }
        for control in [
            hits.new_workspace,
            hits.global_launcher,
            hits.sidebar_toggle,
        ] {
            assert!(control.intersection(body).is_empty(), "{rows}");
            assert!(
                control.intersection(hits.sidebar_divider).is_empty(),
                "{rows}"
            );
        }
    }
}

#[test]
fn the_hidden_sidebar_marks_every_agent_beside_its_workspace() {
    let mut state = shell(busy(), &Config::default());
    state.sidebar_collapsed = true;
    let rows = frame_rows(&state.compose(120, ROWS).unwrap());
    let rail: Vec<String> = rows
        .iter()
        .take(5)
        .map(|row| row.chars().take(3).collect())
        .collect();
    assert_eq!(rail, ["1 ●", "  ○", "2 ●", "3  ", "4  "]);
    assert_eq!(pane_of(click(&mut state, (2, 0))), "ws_1:p1");
    assert_eq!(pane_of(click(&mut state, (0, 1))), "ws_1:p2");
    let method = click(&mut state, (0, 2));
    assert!(
        matches!(&method, Some(Method::WorkspaceFocus(target)) if target.workspace_id == "ws_2"),
        "{method:?}"
    );
}
