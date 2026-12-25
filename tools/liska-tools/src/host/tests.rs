//! The host driven without a terminal: frames go to a ratatui `TestBackend`
//! or `Buffer`, input is crossterm events built by hand.

use std::any::Any;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::Terminal;
use termide_core::{
    CommandResult, ConfirmAction, InputAction, KeyChord, Panel, PanelCommand, PanelEvent,
    RenderContext, SelectAction,
};
use termide_modal::{ActiveModal, ConfirmModal, ModalOutput, ModalResult};

use super::{Host, HostCtx, HostOptions, QuitKeys, Tool};

/// A panel that asks for one thing per key and records what comes back.
#[derive(Default)]
struct Probe {
    keys: Vec<KeyCode>,
    commands: Vec<String>,
    wheel: Vec<i32>,
    mouse_areas: Vec<Rect>,
    mouse_columns: Vec<u16>,
    ticks: usize,
}

impl Panel for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn title(&self) -> String {
        "probe title".into()
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &RenderContext) {
        buf.set_string(
            area.x,
            area.y,
            "PROBE BODY",
            ratatui::style::Style::default(),
        );
    }

    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        self.keys.push(chord.raw.code);
        match chord.raw.code {
            KeyCode::Char('c') => vec![PanelEvent::ShowConfirm {
                message: "Delete it?".into(),
                on_confirm: ConfirmAction::Custom("delete".into()),
            }],
            KeyCode::Char('i') => vec![PanelEvent::ShowInput {
                prompt: "Name".into(),
                initial_value: "a".into(),
                on_submit: InputAction::Custom("rename".into()),
            }],
            KeyCode::Char('s') => vec![PanelEvent::ShowSelect {
                title: "Pick".into(),
                options: vec!["one".into(), "two".into()],
                on_select: SelectAction::Custom("pick".into()),
            }],
            KeyCode::Char('b') => vec![PanelEvent::ShowChoice {
                title: "Choose".into(),
                message: "Which?".into(),
                buttons: vec!["Left".into(), "Right".into()],
                on_select: SelectAction::Custom("choose".into()),
            }],
            KeyCode::Char('e') => vec![PanelEvent::ShowError("it broke".into())],
            KeyCode::Char('m') => vec![PanelEvent::ShowMessage("saved fine".into())],
            KeyCode::Char('x') => vec![PanelEvent::ClosePanel],
            KeyCode::Char('2') => vec![
                PanelEvent::ShowError("first".into()),
                PanelEvent::ShowError("second".into()),
            ],
            KeyCode::Char('o') => vec![PanelEvent::OpenFile("/tmp/x".into())],
            _ => vec![],
        }
    }

    fn handle_mouse(&mut self, event: MouseEvent, panel_area: Rect) -> Vec<PanelEvent> {
        self.mouse_areas.push(panel_area);
        self.mouse_columns.push(event.column);
        vec![]
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        self.wheel.push(delta);
        vec![PanelEvent::NeedsRedraw]
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        self.ticks += 1;
        vec![]
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        self.commands.push(format!("{cmd:?}"));
        CommandResult::None
    }
}

struct ProbeTool {
    panel: Probe,
    quit: QuitKeys,
    footer: Option<String>,
    events: Vec<String>,
    results: Vec<String>,
    tool_ticks: usize,
}

impl ProbeTool {
    fn new() -> Self {
        Self {
            panel: Probe::default(),
            quit: QuitKeys::ALL,
            footer: None,
            events: Vec::new(),
            results: Vec::new(),
            tool_ticks: 0,
        }
    }
}

impl Tool for ProbeTool {
    fn panel(&mut self) -> &mut dyn Panel {
        &mut self.panel
    }

    fn panel_ref(&self) -> &dyn Panel {
        &self.panel
    }

    fn footer(&self) -> Option<String> {
        self.footer.clone()
    }

    fn footer_right(&self) -> Option<String> {
        Some("7/9".into())
    }

    fn quit_keys(&self) -> QuitKeys {
        self.quit
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        &[("p", "probe it")]
    }

    fn wheel_lines(&self) -> i32 {
        3
    }

    fn on_event(&mut self, event: PanelEvent, host: &mut HostCtx) {
        self.events.push(format!("{event:?}"));
        // The tool's own dialog, with a token only it understands.
        let modal = ConfirmModal::new("Tool", "Open /tmp/x?");
        host.open_modal(Box::new(41u32), ActiveModal::Confirm(Box::new(modal)));
    }

    fn on_modal_result(
        &mut self,
        token: Box<dyn Any>,
        result: ModalResult<ModalOutput>,
        host: &mut HostCtx,
    ) {
        let token = token.downcast::<u32>().expect("the token given");
        let yes = matches!(&result, ModalResult::Confirmed(v) if v.get::<bool>() == Some(&true));
        self.results.push(format!("{token} {yes}"));
        host.status("tool answered");
    }

    fn on_tick(&mut self, _host: &mut HostCtx) -> bool {
        self.tool_ticks += 1;
        false
    }
}

const AREA: Rect = Rect::new(0, 0, 60, 16);

fn host() -> Host<ProbeTool> {
    Host::new(ProbeTool::new(), &HostOptions { theme: None })
}

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

fn press(host: &mut Host<ProbeTool>, c: char) {
    host.handle_event(key(KeyCode::Char(c)));
}

fn screen(host: &mut Host<ProbeTool>) -> String {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    text(&buf)
}

fn text(buf: &Buffer) -> String {
    let area = buf.area;
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn commands(host: &Host<ProbeTool>) -> &[String] {
    &host.tool().panel.commands
}

#[test]
fn a_frame_has_the_border_title_panel_and_footer() {
    let mut host = host();
    host.tool_mut().footer = Some("a hint".into());
    let mut terminal = Terminal::new(TestBackend::new(60, 16)).unwrap();
    terminal
        .draw(|frame| host.render(frame.area(), frame.buffer_mut()))
        .unwrap();
    let shown = text(terminal.backend().buffer());
    let rows: Vec<&str> = shown.lines().collect();
    assert!(rows[0].starts_with("╭ probe title "), "{}", rows[0]);
    assert!(rows[1].starts_with("│PROBE BODY"), "{}", rows[1]);
    let last = rows[15];
    assert!(last.starts_with("╰─ a hint "), "{last}");
    assert!(last.ends_with(" 7/9 ─╯"), "{last}");
    assert!(!host.is_dirty());
}

#[test]
fn a_tiny_terminal_draws_nothing_and_does_not_panic() {
    let mut host = host();
    for (w, h) in [(0, 0), (2, 2), (1, 10), (10, 1)] {
        let area = Rect::new(0, 0, w, h);
        host.render(area, &mut Buffer::empty(area));
    }
    host.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
}

#[test]
fn q_ctrl_c_and_ctrl_q_quit() {
    for event in [key(KeyCode::Char('q')), ctrl('c'), ctrl('q')] {
        let mut host = host();
        assert!(!host.should_quit());
        host.handle_event(event);
        assert!(host.should_quit());
        assert!(host.tool().panel.keys.is_empty(), "the panel saw no key");
    }
}

#[test]
fn a_tool_can_keep_q_and_ctrl_c_for_its_panel() {
    let mut host = host();
    host.tool_mut().quit = QuitKeys::CTRL_Q;
    press(&mut host, 'q');
    host.handle_event(ctrl('c'));
    assert!(!host.should_quit());
    assert_eq!(host.tool().panel.keys.len(), 2);
    // Ctrl+C reached the probe, which asked for a confirmation: Ctrl+Q
    // quits from inside the dialog too.
    assert!(host.modal().is_some());
    host.handle_event(ctrl('q'));
    assert!(host.should_quit());
}

#[test]
fn close_panel_quits() {
    let mut host = host();
    press(&mut host, 'x');
    assert!(host.should_quit());
}

#[test]
fn a_confirmation_is_drawn_and_yes_goes_back_as_confirmed() {
    let mut host = host();
    press(&mut host, 'c');
    assert!(matches!(host.modal(), Some(ActiveModal::Confirm(_))));
    let shown = screen(&mut host);
    assert!(shown.contains("Delete it?"), "{shown}");
    assert!(shown.contains("Confirm"), "{shown}");

    // While the dialog is up, keys are the dialog's: q does not quit.
    press(&mut host, 'q');
    assert!(!host.should_quit());
    assert!(host.modal().is_some());

    press(&mut host, 'y');
    assert!(host.modal().is_none());
    assert_eq!(commands(&host), [r#"Confirmed { action: "delete" }"#]);
    assert!(!screen(&mut host).contains("Delete it?"));
}

#[test]
fn a_confirmation_starts_on_no_and_no_or_escape_tell_the_panel_nothing() {
    for answer in [KeyCode::Enter, KeyCode::Esc, KeyCode::Char('n')] {
        let mut host = host();
        press(&mut host, 'c');
        host.handle_event(key(answer));
        assert!(host.modal().is_none());
        assert!(commands(&host).is_empty(), "{answer:?}");
    }
}

#[test]
fn typed_input_goes_back_as_input_submitted() {
    let mut host = host();
    press(&mut host, 'i');
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
    assert!(screen(&mut host).contains("Name"));
    press(&mut host, 'b');
    host.handle_event(Event::Paste("cd".into()));
    assert!(screen(&mut host).contains("abcd"));
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none());
    assert_eq!(
        commands(&host),
        [r#"InputSubmitted { action: "rename", text: "abcd" }"#]
    );
}

#[test]
fn cancelled_input_tells_the_panel_nothing() {
    let mut host = host();
    press(&mut host, 'i');
    host.handle_event(key(KeyCode::Esc));
    assert!(host.modal().is_none());
    assert!(commands(&host).is_empty());
}

#[test]
fn a_selection_goes_back_with_its_index() {
    let mut host = host();
    press(&mut host, 's');
    assert!(screen(&mut host).contains("two"));
    host.handle_event(key(KeyCode::Down));
    host.handle_event(key(KeyCode::Enter));
    assert_eq!(
        commands(&host),
        [r#"SelectionMade { action: "pick", index: 1 }"#]
    );

    let mut host = self::host();
    press(&mut host, 'b');
    assert!(screen(&mut host).contains("Which?"));
    host.handle_event(key(KeyCode::Right));
    host.handle_event(key(KeyCode::Enter));
    assert_eq!(
        commands(&host),
        [r#"SelectionMade { action: "choose", index: 1 }"#]
    );
}

#[test]
fn an_error_is_a_box_dismissed_with_enter() {
    let mut host = host();
    press(&mut host, 'e');
    assert!(matches!(host.modal(), Some(ActiveModal::Info(_))));
    let shown = screen(&mut host);
    assert!(
        shown.contains("it broke") && shown.contains("Error"),
        "{shown}"
    );
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none());
    assert!(commands(&host).is_empty());
}

#[test]
fn the_stop_flag_quits_any_tool_even_from_a_dialog() {
    // What SIGTERM and SIGHUP do (`terminal::run`): the core ending the
    // pane. No key is needed and the tool is not asked.
    let mut host = host();
    host.tool_mut().quit = QuitKeys::CTRL_Q;
    press(&mut host, 'e');
    assert!(host.modal().is_some());
    assert!(!host.should_quit() && !host.stopped());
    host.stop_flag()
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(host.should_quit() && host.stopped());
    assert!(commands(&host).is_empty());
}

#[test]
fn dialogs_asked_for_together_come_one_after_another() {
    let mut host = host();
    press(&mut host, '2');
    assert!(screen(&mut host).contains("first"));
    host.handle_event(key(KeyCode::Enter));
    let shown = screen(&mut host);
    assert!(
        shown.contains("second") && !shown.contains("first"),
        "{shown}"
    );
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none());
}

#[test]
fn a_message_shows_on_the_bottom_border() {
    let mut host = host();
    host.tool_mut().footer = Some("a hint".into());
    press(&mut host, 'm');
    assert!(host.modal().is_none());
    let shown = screen(&mut host);
    let last = shown.lines().last().unwrap();
    assert!(last.contains(" saved fine "), "{last}");
    assert!(!last.contains("a hint"), "the message replaces the hint");
}

#[test]
fn other_events_reach_the_tool_whose_own_dialog_answers_to_it() {
    let mut host = host();
    press(&mut host, 'o');
    assert_eq!(host.tool().events, [r#"OpenFile("/tmp/x")"#]);
    assert!(screen(&mut host).contains("Open /tmp/x?"));
    press(&mut host, 'y');
    assert!(host.modal().is_none());
    assert_eq!(host.tool().results, ["41 true"]);
    assert!(commands(&host).is_empty(), "not routed to the panel");
    assert!(screen(&mut host).contains("tool answered"));
}

#[test]
fn the_wheel_and_clicks_go_to_the_panel_with_its_area() {
    let mut host = host();
    screen(&mut host);
    let mouse = |kind| {
        Event::Mouse(MouseEvent {
            kind,
            column: 5,
            row: 5,
            modifiers: KeyModifiers::NONE,
        })
    };
    host.handle_event(mouse(MouseEventKind::ScrollDown));
    host.handle_event(mouse(MouseEventKind::ScrollUp));
    assert_eq!(host.tool().panel.wheel, [3, -3]);
    assert!(host.is_dirty());
    host.handle_event(mouse(MouseEventKind::Down(MouseButton::Left)));
    assert_eq!(host.tool().panel.mouse_areas, [Rect::new(0, 0, 60, 16)]);
}

#[test]
fn a_click_beside_a_dialog_dismisses_it_and_misses_the_panel() {
    let mut host = host();
    press(&mut host, 'c');
    screen(&mut host);
    host.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(host.modal().is_none());
    assert!(host.tool().panel.mouse_areas.is_empty());
    assert!(commands(&host).is_empty());
}

#[test]
fn paste_resize_focus_and_tick() {
    let mut host = host();
    screen(&mut host);
    assert!(!host.is_dirty());
    host.handle_event(Event::Resize(80, 30));
    assert!(host.is_dirty());
    host.handle_event(Event::Paste("hello".into()));
    host.handle_event(Event::FocusLost);
    assert_eq!(
        commands(&host),
        [
            r#"PasteText { text: "hello" }"#,
            "SetHostFocus { focused: false }"
        ]
    );
    host.tick();
    assert_eq!((host.tool().tool_ticks, host.tool().panel.ticks), (1, 1));
}

#[test]
fn key_releases_are_ignored() {
    let mut host = host();
    host.handle_event(Event::Key(KeyEvent::new_with_kind(
        KeyCode::Char('q'),
        KeyModifiers::NONE,
        crossterm::event::KeyEventKind::Release,
    )));
    assert!(!host.should_quit());
}

#[test]
fn without_a_frame_the_panel_gets_the_left_column_and_clicks_still_land() {
    let mut host = host();
    host.without_frame();
    let text = screen(&mut host);
    let rows: Vec<&str> = text.lines().collect();
    assert!(rows[0].starts_with(" probe title"), "{text}");
    assert!(rows[1].starts_with("PROBE BODY"), "{text}");
    assert!(!text.contains(['│', '╭', '─']), "{text}");
    // The first column on screen is the panel's second one.
    host.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 0,
        row: 1,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(host.tool().panel.mouse_areas, [Rect::new(0, 0, 61, 16)]);
    assert_eq!(host.tool().panel.mouse_columns, [1]);
}

#[test]
fn the_title_loses_the_accent_with_the_keyboard() {
    let mut host = host();
    let title = |host: &mut Host<ProbeTool>| {
        let mut buf = Buffer::empty(AREA);
        host.render(AREA, &mut buf);
        buf[(2, 0)].fg
    };
    let focused = title(&mut host);
    host.handle_event(Event::FocusLost);
    assert!(host.is_dirty());
    assert_ne!(title(&mut host), focused);
    host.handle_event(Event::FocusGained);
    assert_eq!(title(&mut host), focused);
}

#[test]
fn hints_are_dropped_whole_and_help_stays() {
    let hints = "enter open · f3 preview · f5 copy · q quit · ? help";
    assert_eq!(super::fit_hints(hints, 80), hints);
    assert_eq!(
        super::fit_hints(hints, 34),
        "enter open · f3 preview · ? help"
    );
    assert_eq!(super::fit_hints(hints, 12), "? help");
    assert_eq!(super::fit_hints(hints, 3), "");
    assert_eq!(super::fit_hints("read-only · set it", 12), "read-only");
}

#[test]
fn a_path_keeps_its_end_and_other_titles_their_start() {
    assert_eq!(
        super::fit_title("~/work/proj/notes.md", 30),
        "~/work/proj/notes.md"
    );
    assert_eq!(super::fit_title("~/work/proj/notes.md", 10), "…/notes.md");
    assert_eq!(super::fit_title("proj (main) *2", 10), "proj (mai…");
    assert_eq!(super::fit_title("漢字漢字", 5), "漢字…");
}

#[test]
fn question_mark_opens_the_keys_and_escape_leaves_them() {
    let mut host = host();
    press(&mut host, '?');
    let text = screen(&mut host);
    assert!(host.modal().is_some());
    assert!(text.contains("probe it"), "{text}");
    host.handle_event(key(KeyCode::Esc));
    assert!(host.modal().is_none());
}

/// Another theme is chosen in Liska's settings while tools are open.
mod another_theme {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::diff::{DiffOptions, DiffTool};
    use crate::edit::{EditOptions, EditTool};
    use crate::files::FilesTool;
    use crate::git::tests::{isolate_git, repo, settle, settle_first};
    use crate::git::GitTool;
    use crate::theme_config::ConfigFile;
    use crate::view::{ViewOptions, ViewTool};

    /// Dark and light, next to each other in every order, and the terminal's
    /// own colours.
    const THEMES: [&str; 6] = [
        "liska",
        "dracula",
        "catppuccin-latte",
        "terminal",
        "liska-light",
        "gruvbox",
    ];

    fn choose(config: &Path, theme: &str) {
        std::fs::write(config, format!("[theme]\nname = \"{theme}\"\n")).unwrap();
    }

    fn start<T: Tool>(tool: T, config: &Path) -> Host<T> {
        let file = ConfigFile::new(config.into(), Some(config.with_extension("preview")), None);
        Host::with_config_file(tool, &HostOptions { theme: None }, Some(file))
    }

    fn frame<T: Tool>(host: &mut Host<T>) -> Buffer {
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        host.render(area, &mut buf);
        buf
    }

    /// An open tool must look, cell for cell, like one started in the theme.
    fn follows<T: Tool>(what: &str, open: impl Fn() -> T, ready: impl Fn(&mut Host<T>)) {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let started = |theme: &str| {
            choose(&config, theme);
            let mut host = start(open(), &config);
            ready(&mut host);
            host
        };
        let mut live = started(THEMES[0]);
        let mut before = frame(&mut live);
        for theme in THEMES[1..].iter().chain(&THEMES[..1]) {
            choose(&config, theme);
            live.check_config_file();
            assert!(live.is_dirty(), "{what}: {theme} goes unnoticed");
            let now = frame(&mut live);
            assert_ne!(now, before, "{what}: {theme} changes nothing");
            let expected = frame(&mut started(theme));
            let wrong = now.diff(&expected);
            let first = wrong
                .first()
                .map(|(x, y, cell)| format!("({x}, {y}) is {:?} and not {cell:?}", now[(*x, *y)]));
            assert!(
                wrong.is_empty(),
                "{what} in {theme}: {} cells, {first:?}",
                wrong.len()
            );
            before = now;
        }
    }

    fn help<T: Tool>(host: &mut Host<T>) {
        host.handle_event(key(KeyCode::F(1)));
        assert!(host.modal().is_some());
    }

    #[test]
    fn every_tool_follows() {
        isolate_git();
        let (_dir, root) = repo();
        std::fs::write(root.join("a.txt"), "one\nTWO\nthree\n").unwrap();
        let code = root.join("src/lib.rs");
        std::fs::write(&code, "// new\nfn main() { let x = \"text\"; }\n").unwrap();
        let page = root.join("page.md");
        let text = "# Title\n\nA **bold** `word` and a [link](a.txt).\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n";
        std::fs::write(&page, text).unwrap();

        // What is wanted, and no busy sign in braille dots any more.
        let busy = |c: char| ('\u{2801}'..='\u{28ff}').contains(&c);
        let shows =
            |word: &'static str| move |text: &str| text.contains(word) && !text.contains(busy);
        // Without folders, whose sizes are counted in the background.
        let plain = tempfile::tempdir().unwrap();
        std::fs::write(plain.path().join("page.md"), text).unwrap();
        std::fs::write(plain.path().join("a.txt"), "one\n").unwrap();
        let files = || FilesTool::open(Some(plain.path())).unwrap();
        follows("files", files, |host| {
            settle(host, "the files", |_, text| shows("page.md")(text));
        });
        follows("files with its help open", files, |host| {
            settle(host, "the files", |_, text| shows("page.md")(text));
            help(host);
        });
        let git = || GitTool::open(&root).unwrap();
        follows("git", git, |host| {
            settle_first(host, "page.md");
            settle(host, "the changes", |_, text| shows("page.md")(text));
        });
        follows("git with its help open", git, |host| {
            settle_first(host, "page.md");
            settle(host, "the changes", |_, text| shows("page.md")(text));
            help(host);
        });
        for staged in [false, true] {
            let diff = || DiffTool::open(&root.join("a.txt"), DiffOptions { staged }).unwrap();
            let word = if staged { "staged" } else { "TWO" };
            follows("diff", diff, |host| {
                settle(host, "the diff", |_, text| shows(word)(text));
            });
        }
        for path in [&page, &code] {
            let options = || ViewOptions {
                readonly_hint: false,
            };
            follows("view", || ViewTool::open(path, options()).unwrap(), |_| {});
            let edit = || EditTool::open_with_link(path, EditOptions::default(), None).unwrap();
            follows("edit", edit, |_| {});
        }
    }

    #[test]
    fn a_message_without_a_repository_follows() {
        isolate_git();
        let dir = tempfile::tempdir().unwrap();
        let open = || GitTool::open(dir.path()).unwrap();
        follows("git without a repository", open, |_| {});
    }

    #[test]
    fn a_file_that_gives_no_theme_keeps_the_colours() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        choose(&config, "dracula");
        let mut host = start(ProbeTool::new(), &config);
        let dracula = frame(&mut host);
        // Half written, not TOML, and gone: as the core, and without a word.
        for text in ["[theme]\nname = \"liska-li", "broken = = 1\n"] {
            std::fs::write(&config, text).unwrap();
            host.check_config_file();
            assert!(!host.is_dirty(), "{text}");
            assert_eq!(frame(&mut host), dracula, "{text}");
        }
        std::fs::remove_file(&config).unwrap();
        host.check_config_file();
        assert_eq!(frame(&mut host), dracula);
        choose(&config, "liska-light");
        host.check_config_file();
        assert_ne!(frame(&mut host), dracula);
    }

    #[test]
    fn the_tick_notices_by_itself_and_repaints_for_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        choose(&config, "dracula");
        let mut host = start(ProbeTool::new(), &config);
        frame(&mut host);
        let ticks = |host: &mut Host<ProbeTool>, most: Duration| {
            let start = Instant::now();
            while !host.is_dirty() && start.elapsed() < most {
                host.tick();
                std::thread::sleep(Duration::from_millis(20));
            }
            host.is_dirty()
        };
        assert!(!ticks(&mut host, Duration::from_millis(600)), "unchanged");
        choose(&config, "liska-light");
        assert!(ticks(&mut host, Duration::from_secs(5)), "changed");
    }

    #[test]
    fn a_theme_that_is_only_looked_at_shows_at_once_and_goes_again() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        let preview = config.with_extension("preview");
        let custom = "[theme.custom]\naccent = \"#010203\"\n";
        let save = |theme: &str| {
            let text = format!("[theme]\nname = \"{theme}\"\n{custom}");
            std::fs::write(&config, text).unwrap();
        };
        let chosen = |theme: &str| {
            let _ = std::fs::remove_file(&preview);
            save(theme);
            frame(&mut start(ProbeTool::new(), &config))
        };
        let looks = THEMES.map(chosen);
        let dracula = chosen("dracula");
        let mut host = start(ProbeTool::new(), &config);
        assert_eq!(frame(&mut host), dracula);
        for (theme, look) in THEMES.iter().zip(&looks) {
            std::fs::write(&preview, theme).unwrap();
            // The first tick, without waiting for the next look at the config.
            host.tick();
            assert_eq!(frame(&mut host), *look, "{theme}");
        }
        // Escape: the config never said anything else.
        std::fs::remove_file(&preview).unwrap();
        host.tick();
        assert_eq!(frame(&mut host), dracula);
        // Enter: the config says the same before the preview ends.
        std::fs::write(&preview, "liska-light").unwrap();
        host.tick();
        let light = frame(&mut host);
        save("liska-light");
        host.check_config_file();
        assert_eq!(frame(&mut host), light);
        std::fs::remove_file(&preview).unwrap();
        host.tick();
        assert_eq!(frame(&mut host), light);
        // A tool opened while somebody looks starts in that theme.
        std::fs::write(&preview, "gruvbox").unwrap();
        let gruvbox = THEMES.iter().position(|theme| *theme == "gruvbox").unwrap();
        assert_eq!(frame(&mut start(ProbeTool::new(), &config)), looks[gruvbox]);
    }

    #[test]
    fn a_theme_named_outright_stays() {
        let options = HostOptions {
            theme: Some("dracula".into()),
        };
        let mut host = Host::new(ProbeTool::new(), &options);
        frame(&mut host);
        host.check_config_file();
        assert!(!host.is_dirty());
    }
}

#[test]
fn the_bar_shrinks_from_its_least_important_words() {
    use super::{fit_bar, BarItem};
    let items = vec![
        BarItem::new("s", "Stage", true, "stage"),
        BarItem::new("u", "Unstage", false, "unstage"),
        BarItem::new("c", "Commit", true, "commit"),
        BarItem::new("m", "More", false, "more"),
    ];
    let all = [(0, true), (1, true), (2, true), (3, true)];
    assert_eq!(fit_bar(&items, 41), all);
    // More, then Unstage lose their words; the main ones keep theirs.
    assert_eq!(
        fit_bar(&items, 35),
        [(0, true), (1, false), (2, true), (3, false)]
    );
    // Then the main ones, from the right.
    assert_eq!(
        fit_bar(&items, 20),
        [(0, false), (1, false), (2, false), (3, false)]
    );
    // Keys alone that do not fit are left out from the right.
    assert_eq!(fit_bar(&items, 10), [(0, false), (1, false)]);
}
