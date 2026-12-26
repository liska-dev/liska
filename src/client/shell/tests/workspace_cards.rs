//! The sidebar's cards (SPEC 6.7): the trees in them, where they are clicked,
//! and walking through them by key.
use super::*;
use crate::api::schema::Method;
use crate::client::shell::workspace_cards::CardTarget;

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

/// A pane called `name` in the tab `ws:tab`.
fn pane(id: &str, tab: &str, name: &str) -> ClientShellPane {
    let workspace = id.split(':').next().unwrap();
    ClientShellPane {
        pane_id: id.into(),
        workspace_id: workspace.into(),
        tab_id: format!("{workspace}:{tab}"),
        name: name.into(),
        focused: false,
        ..snapshot().panes[0].clone()
    }
}

fn tab(id: &str, label: &str, custom_label: bool) -> ClientShellTab {
    ClientShellTab {
        tab_id: id.into(),
        workspace_id: id.split(':').next().unwrap().into(),
        label: label.into(),
        custom_label,
        focused: false,
        ..snapshot().tabs[0].clone()
    }
}

fn agent(pane: &ClientShellPane, name: &str, status: AgentStatus) -> ClientShellAgent {
    ClientShellAgent {
        pane_id: pane.pane_id.clone(),
        workspace_id: pane.workspace_id.clone(),
        tab_id: pane.tab_id.clone(),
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

/// Four workspaces: the active one with two tabs and four panes, one with an
/// agent that asks, a quiet one, and one whose name leaves no room for its
/// branch.
fn busy() -> ClientShellSnapshot {
    let mut den = workspace("ws_1", "den", Some("main"));
    (den.focused, den.agent_status) = (true, AgentStatus::Working);
    let mut burrow = workspace("ws_2", "burrow", Some("dev"));
    burrow.agent_status = AgentStatus::Blocked;
    let mut long = workspace("ws_4", "a-rather-long-name", Some("main"));
    long.git_ahead_behind = Some((2, 0));
    let mut panes = vec![
        pane("ws_1:p1", "t1", "bash"),
        pane("ws_1:p2", "t1", "claude"),
        pane("ws_1:p3", "t2", "files"),
        pane("ws_1:p4", "t2", "codex"),
        pane("ws_2:p1", "t1", "codex"),
        pane("ws_2:p2", "t1", "bash"),
        pane("ws_3:p1", "t1", "bash"),
        pane("ws_4:p1", "t1", "bash"),
    ];
    panes[0].focused = true;
    let mut asks = agent(&panes[4], "codex", AgentStatus::Blocked);
    asks.title = Some("fix the login page".into());
    let mut first = tab("ws_1:t1", "1", false);
    first.focused = true;
    ClientShellSnapshot {
        focused_tab_id: Some("ws_1:t1".into()),
        focused_pane_id: Some("ws_1:p1".into()),
        workspaces: vec![den, burrow, workspace("ws_3", "attic", Some("main")), long],
        tabs: vec![
            first,
            tab("ws_1:t2", "build", true),
            tab("ws_2:t1", "1", false),
            tab("ws_3:t1", "1", false),
            tab("ws_4:t1", "1", false),
        ],
        agents: vec![
            agent(&panes[1], "claude", AgentStatus::Working),
            agent(&panes[3], "codex", AgentStatus::Idle),
            asks,
        ],
        panes,
        ..snapshot()
    }
}

fn shell(projected: ClientShellSnapshot, config: &Config) -> ClientShellState {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
}

/// A sidebar with this many columns for its cards.
fn width(columns: u16) -> Config {
    let mut config = Config::default();
    config.ui.sidebar_max_width = 40;
    config.ui.sidebar_width = columns + 2;
    config
}

/// The text of the sidebar, without the sides of its frame.
fn side(state: &mut ClientShellState, rows: u16) -> Vec<String> {
    let columns = usize::from(state.sidebar_width);
    frame_rows(&state.compose(120, rows).unwrap())
        .iter()
        .map(|row| row.chars().take(columns - 1).skip(1).collect())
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

/// The same state after the focus has moved to another pane.
fn focus(state: &mut ClientShellState, pane_id: &str) {
    let mut next = (**state.snapshot.as_ref().unwrap()).clone();
    let place = next.panes.iter().find(|pane| pane.pane_id == pane_id);
    let place = place.expect("the pane").clone();
    next.revision += 1;
    next.focused_workspace_id = Some(place.workspace_id.clone());
    next.focused_tab_id = Some(place.tab_id.clone());
    next.focused_pane_id = Some(place.pane_id.clone());
    for workspace in &mut next.workspaces {
        workspace.focused = workspace.workspace_id == place.workspace_id;
    }
    for tab in &mut next.tabs {
        tab.focused = tab.tab_id == place.tab_id;
    }
    for pane in &mut next.panes {
        pane.focused = pane.pane_id == place.pane_id;
    }
    let projection_revision = next.revision;
    state.set_snapshot(Box::new(next));
    state.set_pane_surface(PaneSurfaceFrame {
        projection_revision,
        ..surface()
    });
}

/// A cell of the line that leads to `target`.
fn line(state: &ClientShellState, target: CardTarget) -> (u16, u16) {
    let mut lines = state.hits.card_lines.iter();
    let (rect, _) = lines
        .find(|(_, line)| *line == target)
        .unwrap_or_else(|| panic!("{target:?} is not in view"));
    (rect.x + 8, rect.y)
}

fn pane_line(state: &ClientShellState, id: &str) -> (u16, u16) {
    line(state, CardTarget::Pane(id.into()))
}

fn mark(state: &ClientShellState, id: &str) -> (u16, u16) {
    let mut marks = state.hits.card_marks.iter();
    let (rect, _) = marks.find(|(_, workspace)| workspace == id).unwrap();
    (rect.x, rect.y)
}

#[test]
fn the_active_card_shows_its_tree_and_the_others_their_agents() {
    let mut state = shell(busy(), &Config::default());
    let side = side(&mut state, 22);
    let expected = [
        " workspaces ● 1 needs you ",
        "╭─ ▾ den ───────── main ─╮",
        "│ ┌ bash                 │",
        "│ └ ◐ claude             │",
        "│ build                  │",
        "│ ├ files                │",
        "│ └ ○ codex              │",
        "╰────────────────────────╯",
        "╭─ ▸ burrow ─────── dev ─╮",
        "│ ● codex                │",
        "│   fix the login page   │",
        "│ 2 windows              │",
        "╰────────────────────────╯",
        "╭─ ▸ attic ─────── main ─╮",
        "│ 1 window               │",
        "╰────────────────────────╯",
        "╭─ ▸ a-rather-long-name ─╮",
        "│ 1 window               │",
        "╰───────────── main ↑2 ──╯",
        "                          ",
        "                          ",
        " + new          menu  «   ",
    ];
    for (shown, expected) in side.iter().zip(expected) {
        if expected.starts_with('│') {
            assert_eq!(shown, expected, "{side:#?}");
        }
        // Of a frame's line only its ends and what is written in it matter.
        let text = |row: &str| row.replace('─', " ").split_whitespace().collect::<String>();
        assert_eq!(text(shown), text(expected), "{side:#?}");
    }
}

#[test]
fn a_tab_has_a_line_of_its_own_only_where_somebody_has_named_it() {
    let mut one = busy();
    one.tabs.retain(|tab| tab.tab_id != "ws_1:t2");
    one.panes.retain(|pane| pane.tab_id != "ws_1:t2");
    one.agents.retain(|agent| agent.tab_id != "ws_1:t2");
    let side_of =
        |projected: ClientShellSnapshot| side(&mut shell(projected, &Config::default()), ROWS);
    let shown = side_of(one.clone());
    assert_eq!(shown[2], "│ bash                   │", "{shown:#?}");
    assert_eq!(shown[3], "│ ◐ claude               │", "{shown:#?}");
    one.tabs[0].label = "work".into();
    one.tabs[0].custom_label = true;
    let shown = side_of(one);
    assert_eq!(shown[2], "│ work                   │", "{shown:#?}");
    assert_eq!(shown[3], "│ ├ bash                 │", "{shown:#?}");
    // Two without a name: one pane stands alone, several are held together. Its
    // own number, as older versions suggested, is no name.
    let mut two = busy();
    two.panes.retain(|pane| pane.pane_id != "ws_1:p3");
    two.tabs[1].label = "2".into();
    let shown = side_of(two);
    assert_eq!(shown[2], "│ ┌ bash                 │", "{shown:#?}");
    assert_eq!(shown[3], "│ └ ◐ claude             │", "{shown:#?}");
    assert_eq!(shown[4], "│ ○ codex                │", "{shown:#?}");
}

#[test]
fn orange_is_the_active_card_and_red_the_one_that_needs_the_user() {
    let look = |projected| {
        let mut state = shell(projected, &Config::default());
        let buffer = state.compose(120, ROWS).unwrap().to_ratatui_buffer();
        let buffer = buffer.unwrap();
        let cards = ["ws_1", "ws_2", "ws_3"].map(|id| {
            let card = card(&state, id);
            let name = &buffer[(card.x + 5, card.y)];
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
fn the_panel_has_the_frame_of_a_pane_and_the_background_of_the_tools() {
    use ratatui::style::Color;
    let look = |state: &mut ClientShellState| {
        let buffer = state.compose(120, ROWS).unwrap().to_ratatui_buffer();
        let buffer = buffer.unwrap();
        let corners = [(0, 0), (27, 0), (0, ROWS - 1), (27, ROWS - 1)];
        let symbols = corners.map(|at| buffer[at].symbol().to_owned());
        assert_eq!(symbols, ["╭", "╮", "╰", "╯"]);
        for y in 1..ROWS - 1 {
            assert_eq!(buffer[(0, y)].symbol(), "│", "{y}");
            assert_eq!(buffer[(27, y)].symbol(), "│", "{y}");
        }
        // The frame, and an empty place below the cards.
        (buffer[(0, 0)].fg, buffer[(0, 0)].bg, buffer[(14, 24)].bg)
    };
    for theme in crate::config::THEME_NAMES {
        let config: Config = toml::from_str(&format!("[theme]\nname = \"{theme}\"\n")).unwrap();
        let mut state = shell(busy(), &config);
        let border = state.config.palette.border;
        let tools = state.config.palette.panel_bg;
        assert_eq!(look(&mut state), (border, tools, tools), "{theme}");
    }
    // A colour somebody has chosen stays.
    let own = "[theme.custom]\nsidebar_bg = \"#102030\"\n";
    let mut state = shell(busy(), &toml::from_str(own).unwrap());
    let blue = Color::Rgb(16, 32, 48);
    let border = state.config.palette.border;
    assert_eq!(look(&mut state), (border, blue, blue));
    // Orange while the keys go to it.
    let mut state = shell(busy(), &Config::default());
    state.handle_input_bytes(&[0x02]);
    state.handle_input_bytes(b"w");
    assert_eq!(look(&mut state).0, state.config.palette.accent);
}

#[test]
fn the_lines_of_the_frame_hold_their_words_at_every_width() {
    for columns in 18..=40 {
        let mut config = width(columns - 2);
        config.ui.sidebar_min_width = 18;
        for waits in [0, 1, 2] {
            let mut projected = busy();
            projected.agents[2].agent_status = AgentStatus::Idle;
            for agent in projected.agents.iter_mut().take(waits) {
                agent.agent_status = AgentStatus::Blocked;
            }
            let mut state = shell(projected, &config);
            let rows = frame_rows(&state.compose(120, ROWS).unwrap());
            let line = |y: usize| rows[y].chars().take(columns.into()).collect::<String>();
            let (top, bottom) = (line(0), line(usize::from(ROWS) - 1));
            let at = format!("{columns}, {waits}: {top} {bottom}");
            assert!(top.starts_with('╭') && top.ends_with('╮'), "{at}");
            assert!(bottom.starts_with('╰') && bottom.ends_with('╯'), "{at}");
            for words in [" + new ", " menu ", " « "] {
                assert!(bottom.contains(words), "{at}");
            }
            let count = ["", " ● 1 needs you ", " ● 2 need you "][waits];
            assert!(top.contains(count), "{at}");
            // The name gives way only where both do not fit.
            let fits = waits == 0 || count.chars().count() + 13 <= columns.into();
            assert_eq!(top.contains(" workspaces "), fits, "{at}");
        }
    }
}

#[test]
fn a_state_is_a_circle_of_its_own_shape_at_every_width() {
    for columns in [18, 22, 26, 36] {
        let mut state = shell(busy(), &width(columns));
        let side = side(&mut state, ROWS);
        let text = side.join("\n");
        for shown in ["◐ claude", "○ codex", "● codex", "1 needs"] {
            assert!(text.contains(shown), "{columns}: {shown}\n{text}");
        }
        for word in ["working", "idle"] {
            assert!(!text.contains(word), "{columns}: {word}\n{text}");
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
fn every_state_has_its_own_circle_and_never_a_tick() {
    use AgentStatus::{Blocked, Done, Idle, Working};
    let circles = [Blocked, Working, Done, Idle].map(status_icon);
    assert_eq!(circles, ["●", "◐", "◉", "○"]);
}

#[test]
fn words_a_program_has_for_a_state_are_shown_and_the_usual_ones_are_not() {
    let shown = |columns: u16, label: &str| {
        let mut projected = busy();
        projected.agents[0].state_labels = vec![("working".into(), label.into())];
        side(&mut shell(projected, &width(columns)), ROWS)
    };
    let rows = shown(26, "compacting");
    assert_eq!(rows[3], "│ └ ◐ claude  compacting │", "{rows:#?}");
    // Without room beside the name they stand below it.
    let rows = shown(18, "compacting");
    assert!(rows[3].starts_with("│ └ ◐ claude "), "{rows:#?}");
    assert!(rows[4].contains("compacting"), "{rows:#?}");
    for usual in ["working", " ", ""] {
        let rows = shown(26, usual);
        assert_eq!(rows[3], "│ └ ◐ claude             │", "{usual:?} {rows:#?}");
    }
}

#[test]
fn panes_of_one_name_show_their_folder_when_it_differs() {
    let mut projected = busy();
    projected.panes[2].name = "bash".into();
    projected.panes[2].foreground_cwd = Some("/repo/src/".into());
    let mut state = shell(projected.clone(), &Config::default());
    let shown = side(&mut state, ROWS);
    assert_eq!(shown[2], "│ ┌ bash            repo │", "{shown:#?}");
    assert_eq!(shown[5], "│ ├ bash             src │", "{shown:#?}");
    projected.panes[2].foreground_cwd = Some("C:\\".into());
    projected.panes[0].foreground_cwd = Some("C:\\z\\web".into());
    // A server that does not name its panes yet.
    projected.panes[6].name = String::new();
    let mut state = shell(projected, &Config::default());
    let shown = side(&mut state, ROWS);
    assert!(
        shown[2].contains("web") && shown[5].contains("C:\\"),
        "{shown:#?}"
    );
    state.card_choices.insert("ws_3".into(), true);
    assert!(side(&mut state, ROWS).join("\n").contains("│ window "));
}

#[test]
fn a_server_pane_that_waits_says_not_connected() {
    let mut projected = busy();
    projected.panes[2].name = "web1".into();
    projected.panes[2].ssh_host = Some("web1".into());
    projected.panes[2].ssh_waiting = true;
    let mut state = shell(projected.clone(), &width(30));
    let shown = side(&mut state, ROWS);
    assert!(
        shown
            .iter()
            .any(|row| row.contains("web1") && row.contains("not connected")),
        "{shown:#?}"
    );
    projected.panes[2].ssh_waiting = false;
    let mut state = shell(projected, &width(30));
    assert!(!side(&mut state, ROWS).join("\n").contains("not connected"));
}

#[test]
fn icons_say_what_runs_in_each_window() {
    let mut projected = busy();
    projected.panes[0].kind = Some("shell".into());
    // An agent keeps the circle of its state.
    projected.panes[1].kind = Some("shell".into());
    projected.panes[2].name = "git".into();
    projected.panes[2].kind = Some("git".into());
    let row = |state: &mut ClientShellState, name: &str| {
        let shown = side(state, ROWS);
        shown
            .iter()
            .find(|row| row.contains(name))
            .cloned()
            .unwrap_or_else(|| panic!("no {name} in {shown:#?}"))
    };
    let mut state = shell(projected.clone(), &width(30));
    // A shell has its prompt's last character.
    assert!(row(&mut state, "bash").contains("$ bash"));
    assert!(row(&mut state, "git").contains("± git"));
    let mut powershell = projected.clone();
    powershell.panes[0].kind = Some("shell-angle".into());
    let mut state = shell(powershell, &width(30));
    assert!(row(&mut state, "bash").contains("> bash"));
    assert!(row(&mut state, "claude").contains("◐ claude"));

    let mut nerd = width(30);
    nerd.ui.icons = IconsConfig::Nerd;
    let mut state = shell(projected.clone(), &nerd);
    assert!(row(&mut state, "git").contains("\u{e725} git"));

    let mut off = width(30);
    off.ui.icons = IconsConfig::Off;
    let mut state = shell(projected.clone(), &off);
    let git = row(&mut state, "git");
    assert!(!git.contains('±') && !git.contains('\u{e725}'), "{git}");
    // A change to the settings file shows at once.
    state.config.apply_live_config(&nerd, &[], &[]);
    assert!(row(&mut state, "git").contains("\u{e725} git"));

    // A server that is not connected keeps its icon, in grey, and says so.
    projected.panes[2].name = "web1".into();
    projected.panes[2].kind = Some("ssh".into());
    projected.panes[2].ssh_waiting = true;
    let mut state = shell(projected.clone(), &width(30));
    let web1 = row(&mut state, "web1");
    assert!(
        web1.contains("↔ web1") && web1.contains("not connected"),
        "{web1}"
    );

    // A longer name leaves no room for the words: the grey icon says it alone,
    // and without icons the words stay, shortened.
    projected.panes[2].name = "AswaqMotor".into();
    let mut state = shell(projected.clone(), &width(30));
    let server = row(&mut state, "AswaqMotor");
    assert!(
        server.contains("↔ AswaqMotor") && !server.contains("not"),
        "{server}"
    );
    let mut state = shell(projected, &off);
    let server = row(&mut state, "AswaqMotor");
    assert!(server.contains("not co"), "{server}");
}

#[test]
fn one_click_goes_to_a_pane_a_tab_or_a_workspace() {
    let mut state = shell(busy(), &Config::default());
    state.compose(120, ROWS).unwrap();
    for id in ["ws_1:p1", "ws_1:p4", "ws_2:p1"] {
        let at = pane_line(&state, id);
        assert_eq!(pane_of(click(&mut state, at)), id);
    }
    let build = line(&state, CardTarget::Tab("ws_1:t2".into()));
    let method = click(&mut state, build);
    assert!(
        matches!(&method, Some(Method::TabFocus(target)) if target.tab_id == "ws_1:t2"),
        "{method:?}"
    );
    // The frame, the name, and the line that counts the windows.
    let burrow = card(&state, "ws_2");
    for at in [(0, 1), (6, 0), (4, 3)] {
        let method = click(&mut state, (burrow.x + at.0, burrow.y + at.1));
        assert!(
            matches!(&method, Some(Method::WorkspaceFocus(target)) if target.workspace_id == "ws_2"),
            "{at:?}: {method:?}"
        );
    }
}

#[test]
fn right_click_on_a_line_opens_the_menu_of_its_tab_or_pane() {
    let mut state = shell(busy(), &Config::default());
    state.compose(120, ROWS).unwrap();
    let mut menu = |at| {
        mouse(&mut state, MouseEventKind::Down(MouseButton::Right), at);
        match state.overlay.take() {
            Some(ClientShellOverlay::ContextMenu(menu)) => menu.target,
            other => panic!("no menu but {other:?}"),
        }
    };
    let lines = shell(busy(), &Config::default());
    let mut lines = lines;
    lines.compose(120, ROWS).unwrap();
    let target = menu(line(&lines, CardTarget::Tab("ws_1:t2".into())));
    assert!(matches!(target, ClientContextMenuTarget::Tab { tab_id, .. } if tab_id == "ws_1:t2"));
    // Beside the focused pane, and in another tab, where nothing can be swapped.
    for (id, source) in [("ws_1:p2", Some("ws_1:p1")), ("ws_1:p4", None)] {
        let target = menu(pane_line(&lines, id));
        assert!(
            matches!(&target, ClientContextMenuTarget::Pane { pane_id, source_pane_id, .. }
                if pane_id == id && source_pane_id.as_deref() == source),
            "{target:?}"
        );
    }
    let frame = card(&lines, "ws_2");
    let target = menu((frame.x, frame.y + 1));
    assert!(
        matches!(target, ClientContextMenuTarget::Workspace { workspace_id, .. } if workspace_id == "ws_2")
    );
}

#[test]
fn cards_follow_the_focus_until_they_are_opened_or_folded_by_hand() {
    let path = std::env::temp_dir().join(format!("liska-cards-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let config =
        || ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let new = |projected: ClientShellSnapshot| {
        let mut state = ClientShellState::new(config());
        state.set_snapshot(Box::new(projected));
        state.set_pane_surface(surface());
        state
    };
    let open = |state: &mut ClientShellState| {
        state.compose(120, 40).unwrap();
        let lines = side(state, 40);
        ["den", "burrow", "attic"]
            .map(|name| lines.iter().any(|row| row.contains(&format!("▾ {name}"))))
    };
    let mut state = new(busy());
    assert_eq!(open(&mut state), [true, false, false]);
    focus(&mut state, "ws_2:p2");
    assert_eq!(open(&mut state), [false, true, false], "with the focus");

    // Opened by hand it stays open, also the next time Liska starts.
    let at = mark(&state, "ws_3");
    assert!(click(&mut state, at).is_none());
    assert_eq!(open(&mut state), [false, true, true]);
    focus(&mut state, "ws_1:p1");
    assert_eq!(open(&mut state), [true, false, true]);
    assert_eq!(open(&mut new(busy())), [true, false, true]);

    // Folded while active it stays folded; opened again it follows the focus.
    let at = mark(&state, "ws_1");
    click(&mut state, at);
    assert_eq!(open(&mut state), [false, false, true]);
    assert_eq!(open(&mut new(busy())), [false, false, true]);
    let at = mark(&state, "ws_1");
    click(&mut state, at);
    let at = mark(&state, "ws_3");
    click(&mut state, at);
    assert_eq!(open(&mut state), [true, false, false]);
    assert!(state.card_choices.is_empty());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn navigate_mode_walks_through_every_line() {
    let mut state = shell(busy(), &Config::default());
    state.compose(120, ROWS).unwrap();
    let enter = |state: &mut ClientShellState| {
        assert!(state.handle_input_bytes(&[0x02]).actions.is_empty());
        state.handle_input_bytes(b"w");
        assert_eq!(state.mode, ClientShellMode::Navigate);
    };
    let down = |state: &mut ClientShellState, times: usize| {
        for _ in 0..times {
            assert!(state.handle_input_bytes(b"\x1b[B").actions.is_empty());
        }
    };
    let go = |state: &mut ClientShellState| {
        let action = state.handle_input_bytes(b"\r").actions.remove(0);
        assert_eq!(state.mode, ClientShellMode::Terminal);
        match action {
            ClientShellAction::Endpoint { request, .. } => request.method,
            other => panic!("{other:?}"),
        }
    };
    // den, bash, claude, build, files, codex, burrow, codex, attic
    enter(&mut state);
    down(&mut state, 2);
    assert_eq!(pane_of(Some(go(&mut state))), "ws_1:p2");
    enter(&mut state);
    down(&mut state, 3);
    assert!(matches!(go(&mut state), Method::TabFocus(target) if target.tab_id == "ws_1:t2"));
    enter(&mut state);
    down(&mut state, 6);
    assert!(
        matches!(go(&mut state), Method::WorkspaceFocus(target) if target.workspace_id == "ws_2")
    );
    enter(&mut state);
    state.handle_input_bytes(b"\x1b[A");
    assert!(
        matches!(go(&mut state), Method::WorkspaceFocus(target) if target.workspace_id == "ws_4")
    );

    // The line is filled, not its card; space folds the card it is in.
    enter(&mut state);
    down(&mut state, 4);
    let buffer = state
        .compose(120, ROWS)
        .unwrap()
        .to_ratatui_buffer()
        .unwrap();
    let chosen = state.config.palette.selection_bg;
    let (x, y) = pane_line(&state, "ws_1:p3");
    assert_eq!(buffer[(x, y)].bg, chosen);
    assert_ne!(buffer[(x, y - 1)].bg, chosen);
    state.handle_input_bytes(b" ");
    assert_eq!(state.mode, ClientShellMode::Navigate);
    let folded = side(&mut state, ROWS);
    assert!(folded[1].starts_with("╭─ ▸ den"), "{folded:#?}");
    state.handle_input_bytes(b" ");
    assert!(side(&mut state, ROWS)[1].starts_with("╭─ ▾ den"));
    down(&mut state, 1);
    assert_eq!(pane_of(Some(go(&mut state))), "ws_1:p1");
}

#[test]
fn the_top_line_counts_who_waits_and_leads_there_also_out_of_view() {
    let mut projected = busy();
    for number in 5..20 {
        let id = format!("ws_{number}");
        projected.workspaces.push(workspace(&id, &id, None));
    }
    projected.workspaces.last_mut().unwrap().agent_status = AgentStatus::Blocked;
    let far = pane("ws_19:p1", "t1", "gemini");
    projected
        .agents
        .push(agent(&far, "gemini", AgentStatus::Blocked));
    projected.panes.push(far);
    projected.tabs.push(tab("ws_19:t1", "1", false));
    let mut state = shell(projected, &Config::default());
    let text = side(&mut state, 16).join("\n");
    assert!(
        text.contains("● 2 need you") && !text.contains("gemini"),
        "{text}"
    );
    let (top, _) = state.hits.waiting_agent.clone().unwrap();
    assert_eq!(pane_of(click(&mut state, (top.x, top.y))), "ws_2:p1");

    // From there to the next one, which comes into view.
    focus(&mut state, "ws_2:p1");
    state.compose(120, 16).unwrap();
    assert_eq!(pane_of(click(&mut state, (top.x, top.y))), "ws_19:p1");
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
fn worktrees_stand_in_under_their_repository_and_are_hidden_from_its_menu() {
    let mut state = shell(with_worktrees(), &Config::default());
    let shown = side(&mut state, ROWS);
    let (parent, child) = (card(&state, "ws_1"), card(&state, "ws_2"));
    assert_eq!((child.x, child.right()), (parent.x + 2, parent.right()));
    // A worktree without a name of its own is called by its branch.
    let row = &shown[usize::from(child.y)];
    assert!(row.starts_with("  ╭─ ▸ dev ─"), "{shown:#?}");

    // Beside the mark a press takes hold of the card.
    let beside = (parent.x + 2, parent.y);
    mouse(&mut state, MouseEventKind::Down(MouseButton::Left), beside);
    assert!(state.workspace_press.is_some());
    mouse(&mut state, MouseEventKind::Up(MouseButton::Left), beside);

    state.toggle_collapsed_group(&ClientEndpointId::Local, "repo".into());
    let hidden = side(&mut state, ROWS);
    let bottom = card(&state, "ws_1").bottom() - 1;
    let row = &hidden[usize::from(bottom)];
    assert!(row.starts_with("╰─ ● +2 worktrees ─"), "{hidden:#?}");
    assert!(!hidden.join("\n").contains("dev"), "{hidden:#?}");
    // A click on that brings them back.
    assert!(click(&mut state, (5, bottom)).is_none());
    assert!(side(&mut state, ROWS).join("\n").contains("▸ dev"));

    let mut calm = with_worktrees();
    calm.workspaces[1].agent_status = AgentStatus::Idle;
    calm.agents[2].agent_status = AgentStatus::Idle;
    let mut state = shell(calm, &Config::default());
    state.toggle_collapsed_group(&ClientEndpointId::Local, "repo".into());
    let shown = side(&mut state, ROWS);
    assert!(shown.join("\n").contains("╰─ +2 worktrees ─"), "{shown:#?}");
}

#[test]
fn a_card_higher_than_the_sidebar_scrolls_by_lines_and_follows_the_focus() {
    let mut projected = busy();
    projected.panes.retain(|pane| pane.workspace_id != "ws_1");
    projected.agents.clear();
    projected.tabs.retain(|tab| tab.tab_id != "ws_1:t2");
    for number in 1..=12 {
        let mut pane = pane(&format!("ws_1:p{number}"), "t1", &format!("shell {number}"));
        pane.focused = number == 1;
        projected.panes.push(pane);
    }
    let mut state = shell(projected, &Config::default());
    let top = side(&mut state, 10).join("\n");
    assert!(
        top.contains("shell 7") && !top.contains("shell 8 "),
        "{top}"
    );
    let body = state.hits.workspace_body;
    mouse(&mut state, MouseEventKind::ScrollDown, (body.x, body.y));
    let down = side(&mut state, 10).join("\n");
    assert!(
        down.contains("shell 10") && !down.contains("shell 2 "),
        "{down}"
    );
    // What is clicked is what is seen.
    assert_eq!(pane_of(click(&mut state, (body.x + 4, body.y))), "ws_1:p3");

    focus(&mut state, "ws_1:p12");
    let end = side(&mut state, 10).join("\n");
    assert!(end.contains("shell 12"), "{end}");
    focus(&mut state, "ws_1:p1");
    let start = side(&mut state, 10).join("\n");
    assert!(start.contains("shell 1 "), "{start}");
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
    let burrow = card(&state, "ws_2");
    let row = |line: u16| side[usize::from(burrow.y + line)].as_str();
    assert!(
        row(0).starts_with("╭─ ▸ burrow ─") && !row(0).contains("dev"),
        "{side:#?}"
    );
    assert!(
        row(1).contains("● blocked") && row(2).contains("dev"),
        "{side:#?}"
    );
    assert!(row(3).contains("codex · needs you"), "{side:#?}");
    assert!(row(4).contains("2 windows"), "{side:#?}");
    // In a tree they stand behind its lines.
    let claude = side.iter().find(|row| row.contains("claude")).unwrap();
    assert!(claude.starts_with("│ └ claude · working"), "{side:#?}");
    let at = pane_line(&state, "ws_1:p2");
    assert_eq!(pane_of(click(&mut state, at)), "ws_1:p2");
}

#[test]
fn by_urgency_agents_are_sorted_in_folded_cards_but_never_in_a_tree() {
    let mut projected = busy();
    projected.agents[1].agent_status = AgentStatus::Blocked;
    let order = |state: &mut ClientShellState| {
        state.compose(120, ROWS).unwrap();
        let hits = state.hits.agents.iter();
        hits.map(|(_, pane)| pane.clone()).collect::<Vec<_>>()
    };
    let mut state = shell(projected, &Config::default());
    let place = ["ws_1:p2", "ws_1:p4", "ws_2:p1"];
    assert_eq!(order(&mut state), place);
    state.toggle_agent_sort(&mut ClientShellInput::default());
    assert_eq!(order(&mut state), place, "the tree keeps its tabs");
    state.card_choices.insert("ws_1".into(), false);
    assert_eq!(order(&mut state), ["ws_1:p4", "ws_1:p2", "ws_2:p1"]);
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
        for (index, (rect, line)) in hits.card_lines.iter().enumerate() {
            let (CardTarget::Tab(id) | CardTarget::Pane(id)) = line else {
                panic!("{line:?}");
            };
            let card = card(&state, id.split(':').next().unwrap());
            assert!(inside(card, *rect), "{rows}: {rect:?} in {card:?}");
            for (other, _) in &hits.card_lines[index + 1..] {
                assert!(rect.intersection(*other).is_empty(), "{rows}");
            }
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
    assert_eq!(rail, ["1 ◐", "  ○", "2 ●", "3  ", "4  "]);
    assert_eq!(pane_of(click(&mut state, (2, 0))), "ws_1:p2");
    assert_eq!(pane_of(click(&mut state, (0, 1))), "ws_1:p4");
    let method = click(&mut state, (0, 2));
    assert!(
        matches!(&method, Some(Method::WorkspaceFocus(target)) if target.workspace_id == "ws_2"),
        "{method:?}"
    );
}

/// Every cell of the window, and whether it has a background of its own.
fn unpainted(buffer: &ratatui::buffer::Buffer) -> Vec<(u16, u16)> {
    let area = buffer.area;
    (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .filter(|at| buffer[*at].bg == ratatui::style::Color::Reset)
        .collect()
}

#[test]
fn a_light_theme_leaves_no_cell_to_a_dark_terminal() {
    use crate::terminal_theme::{DefaultColorKind, RgbColor};
    let window = |theme: &str, terminal: Option<u8>, change: &dyn Fn(&mut ClientShellState)| {
        let config: Config = toml::from_str(&format!("[theme]\nname = \"{theme}\"\n")).unwrap();
        let mut state = shell(busy(), &config);
        if let Some(shade) = terminal {
            let (r, g, b) = (shade, shade, shade);
            let kind = DefaultColorKind::Background;
            state.host_theme = state.host_theme.with_color(kind, RgbColor { r, g, b });
        }
        change(&mut state);
        let frame = state.compose(120, ROWS).unwrap();
        (frame.to_ratatui_buffer().unwrap(), state)
    };
    let plain: &dyn Fn(&mut ClientShellState) = &|_| {};
    for theme in ["liska-light", "solarized-light", "gruvbox-light"] {
        for terminal in [None, Some(12), Some(250)] {
            let (buffer, state) = window(theme, terminal, plain);
            assert_eq!(unpainted(&buffer), [], "{theme} {terminal:?}");
            let paper = state.config.palette.panel_bg;
            // The frame of the sidebar, a place in it, and one in a pane.
            for at in [(0, 0), (14, 24), (100, 15)] {
                assert_eq!(buffer[at].bg, paper, "{theme} {at:?}");
            }
        }
        // Also with a window on top, the hidden sidebar, and while walking.
        let opened: [&dyn Fn(&mut ClientShellState); 3] = [
            &|state| state.open_settings_overlay(),
            &|state| state.sidebar_collapsed = true,
            &|state| {
                state.handle_input_bytes(&[0x02]);
                state.handle_input_bytes(b"w");
            },
        ];
        for open in opened {
            assert_eq!(unpainted(&window(theme, Some(12), open).0), [], "{theme}");
        }
    }
    // Dark in a dark terminal, the panes are its own; in a light one they are
    // painted.
    let (buffer, _) = window("liska", Some(12), plain);
    assert_eq!(buffer[(100, 15)].bg, ratatui::style::Color::Reset);
    assert_eq!(unpainted(&window("liska", Some(250), plain).0), []);
}

/// The tab bar of `busy`, where the second tab of the open workspace has a
/// name of its own.
fn tab_bar(state: &mut ClientShellState, columns: u16) -> String {
    let rows = frame_rows(&state.compose(28 + columns, ROWS).unwrap());
    rows[0].chars().skip(28).collect()
}

/// Also narrow windows keep the sidebar, so that the bar starts after it.
fn with_sidebar() -> Config {
    let mut config = Config::default();
    config.ui.sidebar_auto_collapse_width = 0;
    config.ui.mobile_width_threshold = 0;
    config
}

fn named() -> ClientShellSnapshot {
    let mut projected = busy();
    projected.tabs[0].name = "bash".into();
    projected.tabs[1].name = "files".into();
    // The second one is the fifth ever opened; what counts is its place.
    (projected.tabs[0].number, projected.tabs[1].number) = (1, 5);
    projected
}

#[test]
fn tabs_stand_in_one_row_between_lines_and_the_open_one_is_filled() {
    let mut state = shell(named(), &with_sidebar());
    let frame = state.compose(88, ROWS).unwrap();
    let rows = frame_rows(&frame);
    let bar = rows[0].chars().skip(28).collect::<String>();
    assert_eq!(bar.trim_end(), " bash ◐ × ▏build ○▕ +");
    // The windows begin right below it.
    assert!(rows[1].chars().nth(28) != Some(' '), "{rows:#?}");

    // The open one is filled from edge to edge; the others have their lines.
    let buffer = frame.to_ratatui_buffer().unwrap();
    let palette = state.config.palette.clone();
    for x in 28..47 {
        let filled = if x < 38 {
            palette.accent
        } else {
            palette.panel_bg
        };
        assert_eq!(buffer[(x, 0)].bg, filled, "{x}");
    }
    for x in [38, 46] {
        assert_eq!(buffer[(x, 0)].fg, palette.border, "{x}");
    }
    assert_eq!(state.hits.tabs[0].0, Rect::new(28, 0, 10, 1));
    assert_eq!(state.hits.new_tab, Rect::new(47, 0, 3, 1));
    let (close, tab_id) = state.hits.tab_close.clone().unwrap();
    assert_eq!(
        (buffer[(close.x + 1, close.y)].symbol(), &*tab_id),
        ("×", "ws_1:t1")
    );

    // The name only, without an agent. A server that does not name its tabs yet
    // leaves nothing but the number.
    let mut plain = named();
    plain.agents.clear();
    plain.tabs[1].custom_label = false;
    plain.tabs[0].name = String::new();
    let bar = tab_bar(&mut shell(plain, &with_sidebar()), 60);
    assert!(bar.starts_with(" 1 × ▏files▕ + "), "{bar:?}");
}

#[test]
fn tabs_side_by_side_share_the_line_between_them() {
    let mut projected = named();
    projected.agents.clear();
    for number in [3, 4] {
        let mut tab = projected.tabs[1].clone();
        tab.tab_id = format!("ws_1:t{number}");
        tab.label = format!("tab{number}");
        projected.tabs.insert(number - 1, tab);
    }
    let bar = tab_bar(&mut shell(projected, &with_sidebar()), 60);
    assert_eq!(bar.trim_end(), " bash × ▏build▕ tab3▕ tab4▕ +");
}

#[test]
fn names_get_shorter_before_the_tabs_scroll_and_the_open_one_never() {
    let mut projected = named();
    projected.agents.clear();
    projected.tabs[0].name = "a-rather-long-name".into();
    projected.tabs[1].label = "another-rather-long-name".into();
    projected.panes.retain(|pane| pane.pane_id.ends_with("p1"));
    let mut state = shell(projected, &with_sidebar());
    for (columns, shown) in [
        (51, "▏another-rather-long-name▕"),
        (46, "▏another-rather-lon…▕"),
        (36, "▏another-…▕"),
        (35, "▏another…▕"),
    ] {
        let bar = tab_bar(&mut state, columns);
        assert!(bar.contains(" a-rather-long-name × "), "{columns}: {bar}");
        assert!(bar.contains(shown), "{columns}: {bar}");
        assert!(!bar.contains(" < "), "{columns}: {bar}");
    }
    let bar = tab_bar(&mut state, 34);
    assert!(bar.contains(" < ") && bar.contains(" > "), "{bar}");
}

#[test]
fn a_second_press_renames_a_tab_and_never_closes_the_next() {
    let press = |state: &mut ClientShellState, at: (u16, u16)| {
        let down = mouse(state, MouseEventKind::Down(MouseButton::Left), at);
        let up = mouse(state, MouseEventKind::Up(MouseButton::Left), at);
        let actions = down.actions.into_iter().chain(up.actions);
        let methods = actions.filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => Some(request.method),
            _ => None,
        });
        methods.collect::<Vec<_>>()
    };
    let mark = |state: &ClientShellState| {
        let (rect, _) = state.hits.tab_close.clone().unwrap();
        (rect.x + 1, rect.y)
    };
    let mut quiet = named();
    quiet.agents.clear();
    // Without the question, where a tab goes at once.
    let mut never = Config::default();
    never.ui.confirm_close = false;
    let mut state = shell(quiet.clone(), &never);
    state.compose(120, ROWS).unwrap();
    let close = mark(&state);
    assert!(
        matches!(&press(&mut state, close)[..], [Method::TabClose(target)] if target.tab_id == "ws_1:t1")
    );
    // Pressed again before it is gone: nothing more to do.
    assert!(press(&mut state, close).is_empty());
    assert!(state.overlay.is_none());

    // The next tab is open now, and its mark is where the first one was.
    let mut next = quiet.clone();
    next.revision += 1;
    next.tabs.remove(0);
    next.tabs[0].focused = true;
    next.focused_tab_id = Some("ws_1:t2".into());
    let projection_revision = next.revision;
    state.set_snapshot(Box::new(next));
    state.set_pane_surface(PaneSurfaceFrame {
        projection_revision,
        ..surface()
    });
    state.compose(120, ROWS).unwrap();
    let close = mark(&state);
    assert!(
        press(&mut state, close).is_empty(),
        "not meant for this one"
    );

    let mut state = shell(quiet, &Config::default());
    state.compose(120, ROWS).unwrap();
    let (rect, _) = state.hits.tabs[1].clone();
    let at = (rect.x + 3, rect.y);
    assert!(
        matches!(&press(&mut state, at)[..], [Method::TabFocus(target)] if target.tab_id == "ws_1:t2")
    );
    assert!(press(&mut state, at).is_empty());
    assert!(matches!(
        &state.overlay,
        Some(ClientShellOverlay::Rename(rename)) if rename.title == "rename tab"
    ));
}

#[test]
fn closing_a_tab_asks_and_says_what_it_would_lose() {
    let asked = |projected: ClientShellSnapshot, config: &Config| {
        let mut state = shell(projected, config);
        state.compose(120, ROWS).unwrap();
        let mut outcome = ClientShellInput::default();
        state.request_tab_close("ws_1:t1".into(), &mut outcome);
        match state.overlay.take() {
            Some(ClientShellOverlay::ConfirmClose(confirm)) => {
                assert!(outcome.actions.is_empty());
                let shown = format!("{} {}", confirm.title, confirm.detail);
                // Escape: the keys go to the pane again.
                state.overlay = Some(ClientShellOverlay::ConfirmClose(confirm));
                state.handle_input_bytes(b"\x1b");
                assert!(state.overlay.is_none());
                assert_eq!(state.mode, ClientShellMode::Terminal);
                Some(shown)
            }
            _ => None,
        }
    };
    let config = Config::default();
    let working = "Close tab? bash — claude is working";
    assert_eq!(asked(named(), &config).as_deref(), Some(working));
    let mut idle = named();
    idle.agents[0].agent_status = AgentStatus::Idle;
    let count = "Close tab? bash — 2 windows";
    assert_eq!(asked(idle.clone(), &config).as_deref(), Some(count));
    idle.tabs[0].unsaved = true;
    idle.agents[0].agent_status = AgentStatus::Blocked;
    let both = "Close tab? bash — unsaved changes in the editor, claude needs you";
    assert_eq!(asked(idle, &config).as_deref(), Some(both));
    // Who does not want to be asked is not.
    let mut never = Config::default();
    never.ui.confirm_close = false;
    assert_eq!(asked(named(), &never), None);
}

#[test]
fn a_double_click_on_the_mark_leaves_the_question_open() {
    let mut state = shell(named(), &Config::default());
    state.compose(120, ROWS).unwrap();
    let (rect, _) = state.hits.tab_close.clone().unwrap();
    let press = |state: &mut ClientShellState, at: (u16, u16)| {
        let outcome = mouse(state, MouseEventKind::Down(MouseButton::Left), at);
        assert!(outcome.actions.is_empty());
        state.compose(120, ROWS).unwrap();
        matches!(state.overlay, Some(ClientShellOverlay::ConfirmClose(_)))
    };
    assert!(press(&mut state, (rect.x + 1, rect.y)));
    assert!(press(&mut state, (rect.x + 1, rect.y)));
    assert!(!press(&mut state, (rect.x + 1, rect.y + 20)), "dismissed");
    // However soon after that, the next press asks again.
    assert!(press(&mut state, (rect.x + 1, rect.y)));
    state.handle_input_bytes(b"\x1b");
    assert!(state.overlay.is_none());
    assert!(press(&mut state, (rect.x + 1, rect.y)));
}
