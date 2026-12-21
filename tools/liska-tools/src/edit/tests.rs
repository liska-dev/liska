//! The editor through the host, on real files in a temporary directory.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::*;
use crate::host::{Host, HostOptions};

const AREA: Rect = Rect::new(0, 0, 80, 24);

const SOURCE: &str = "// a comment\npub fn answer() -> u32 {\n    42\n}\n";

fn host_for(tool: EditTool) -> Host<EditTool> {
    Host::new(tool, &HostOptions { theme: None })
}

fn open(path: &Path) -> Host<EditTool> {
    host_for(EditTool::open_with_link(path, EditOptions::default(), None).unwrap())
}

fn file(dir: &tempfile::TempDir, name: &str, text: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn frame(host: &mut Host<EditTool>) -> Buffer {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    buf
}

fn rows(buf: &Buffer) -> Vec<String> {
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn screen(host: &mut Host<EditTool>) -> String {
    rows(&frame(host)).join("\n")
}

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

fn save_as_key() -> Event {
    Event::Key(KeyEvent::new(
        KeyCode::Char('S'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ))
}

fn type_text(host: &mut Host<EditTool>, text: &str) {
    for c in text.chars() {
        let code = if c == '\n' {
            KeyCode::Enter
        } else {
            KeyCode::Char(c)
        };
        host.handle_event(key(code));
    }
}

/// Clear a dialog's input field and type `text` into it.
fn retype(host: &mut Host<EditTool>, text: &str) {
    host.handle_event(key(KeyCode::End));
    for _ in 0..300 {
        host.handle_event(key(KeyCode::Backspace));
    }
    host.handle_event(Event::Paste(text.to_string()));
}

/// Make the next tick look at the disk, whatever the watch interval.
fn watch_now(host: &mut Host<EditTool>) {
    host.tool_mut().last_watch = Instant::now() - WATCH_EVERY;
    host.tick();
}

/// Tick for a while, for work on other threads to land.
fn settle(host: &mut Host<EditTool>) {
    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(20));
        watch_now(host);
    }
}

/// Tick until `done`. The limit is generous: the whole test set runs git on
/// every core at once.
fn tick_until(host: &mut Host<EditTool>, mut done: impl FnMut(&mut Host<EditTool>) -> bool) {
    let start = Instant::now();
    while !done(host) {
        assert!(start.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(20));
        host.tick();
    }
}

fn text(host: &Host<EditTool>) -> String {
    host.tool().editor().content_string()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_source_file_is_drawn_highlighted_with_title_and_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "lib.rs", SOURCE);
    let mut host = open(&path);
    let buf = frame(&mut host);
    let rows = rows(&buf);
    assert!(rows[0].contains(" lib.rs "), "{}", rows[0]);
    assert!(rows[1].contains("// a comment"), "{}", rows[1]);
    assert!(rows[2].contains("pub fn answer() -> u32 {"));
    assert!(rows[23].contains("Rust · 1:1"), "{}", rows[23]);
    // The keyword and the comment are not drawn in one colour.
    let at = |needle: &str, y: usize| {
        let x = rows[y].find(needle).unwrap();
        buf[(rows[y][..x].chars().count() as u16, y as u16)].fg
    };
    assert_ne!(at("// a", 1), at("pub", 2));
    assert_ne!(at("pub", 2), at("answer", 2));
}

#[test]
fn typing_edits_the_buffer_and_marks_the_title() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = open(&path);
    assert!(!screen(&mut host).contains("notes.txt*"));
    // `q` is a letter here, not the way out.
    type_text(&mut host, "quiet ");
    assert!(!host.should_quit());
    assert_eq!(text(&host), "quiet one\n");
    let shown = screen(&mut host);
    assert!(shown.contains("notes.txt*"), "{shown}");
    assert!(shown.contains("quiet one"));
    assert_eq!(read(&path), "one\n", "nothing is written before a save");
}

#[test]
fn ctrl_s_saves_and_clears_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = open(&path);
    type_text(&mut host, "zero\n");
    host.handle_event(ctrl('s'));
    assert_eq!(read(&path), "zero\none\n");
    assert!(host.modal().is_none());
    assert!(!screen(&mut host).contains("notes.txt*"));
    // Our own write is not taken for someone else's.
    watch_now(&mut host);
    assert!(host.modal().is_none());
    assert!(!host.tool().editor().has_external_change());
}

#[test]
fn save_as_asks_for_a_path_and_moves_the_buffer_there() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = open(&path);
    type_text(&mut host, "x");
    host.handle_event(save_as_key());
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
    let shown = screen(&mut host);
    assert!(shown.contains(SAVE_AS_TITLE), "{shown}");
    // A relative name lands next to the file.
    retype(&mut host, "copy.rs");
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none(), "{}", screen(&mut host));
    let copy = dir.path().join("copy.rs");
    assert_eq!(read(&copy), "xone\n");
    assert_eq!(read(&path), "one\n");
    assert_eq!(host.tool().path(), Some(copy.as_path()));
    let shown = screen(&mut host);
    assert!(shown.contains(" copy.rs "), "{shown}");
    assert!(
        shown.contains("Rust"),
        "the new name picks the syntax: {shown}"
    );
    // Later saves go to the new file.
    type_text(&mut host, "y");
    host.handle_event(ctrl('s'));
    assert_eq!(read(&copy), "xyone\n");
}

#[test]
fn save_as_over_another_file_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let other = file(&dir, "other.txt", "precious\n");
    let save_as = |host: &mut Host<EditTool>| {
        host.handle_event(save_as_key());
        retype(host, other.to_str().unwrap());
        host.handle_event(key(KeyCode::Enter));
    };
    let mut host = open(&path);
    save_as(&mut host);
    assert!(matches!(host.modal(), Some(ActiveModal::Confirm(_))));
    assert!(screen(&mut host).contains("Replace other.txt?"));
    // The question starts on "No".
    host.handle_event(key(KeyCode::Enter));
    assert_eq!(read(&other), "precious\n");
    assert_eq!(host.tool().path(), Some(path.as_path()));

    save_as(&mut host);
    host.handle_event(key(KeyCode::Char('y')));
    assert!(host.modal().is_none());
    assert_eq!(read(&other), "one\n");
    assert_eq!(host.tool().path(), Some(other.as_path()));
}

#[test]
fn a_cancelled_save_as_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = open(&path);
    type_text(&mut host, "x");
    host.handle_event(save_as_key());
    host.handle_event(key(KeyCode::Esc));
    assert!(host.modal().is_none());
    assert_eq!(host.tool().path(), Some(path.as_path()));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_missing_file_is_a_new_buffer_created_by_the_first_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/new.rs");
    let mut host = open(&path);
    assert!(!path.exists());
    let shown = screen(&mut host);
    assert!(shown.contains(" new.rs [new] "), "{shown}");
    assert!(shown.contains("Rust"), "{shown}");
    // Nothing typed: leaving creates nothing and asks nothing.
    host.handle_event(ctrl('q'));
    assert!(host.should_quit());
    assert!(!path.exists());

    let mut host = open(&path);
    type_text(&mut host, "fn main() {");
    assert!(screen(&mut host).contains(" new.rs* [new] "));
    assert!(!path.exists());
    host.handle_event(ctrl('s'));
    assert!(host.modal().is_none(), "the name is known: no dialog");
    assert_eq!(read(&path), "fn main() {}");
    let shown = screen(&mut host);
    assert!(shown.contains(" new.rs "), "{shown}");
    assert!(!shown.contains("[new]"));
    // From here it is an ordinary file.
    host.handle_event(key(KeyCode::End));
    type_text(&mut host, "\n");
    host.handle_event(ctrl('s'));
    assert_eq!(read(&path), "fn main() {}\n");
}

#[test]
fn a_directory_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    assert!(EditTool::open_with_link(dir.path(), EditOptions::default(), None).is_err());
}

#[test]
fn ctrl_q_quits_a_clean_editor_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = open(&file(&dir, "notes.txt", "one\n"));
    host.handle_event(ctrl('q'));
    assert!(host.should_quit());
}

/// An editor with unsaved text and the quit dialog up.
fn quitting(path: &Path) -> Host<EditTool> {
    let mut host = open(path);
    type_text(&mut host, "new ");
    host.handle_event(ctrl('q'));
    assert!(!host.should_quit());
    assert!(matches!(host.modal(), Some(ActiveModal::Choice(_))));
    let shown = screen(&mut host);
    for word in [UNSAVED_TITLE, BUTTON_SAVE, BUTTON_DISCARD, BUTTON_CANCEL] {
        assert!(shown.contains(word), "{word}: {shown}");
    }
    host
}

#[test]
fn quitting_with_unsaved_changes_can_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = quitting(&path);
    host.handle_event(key(KeyCode::Enter));
    assert!(host.should_quit());
    assert_eq!(read(&path), "new one\n");
}

#[test]
fn quitting_with_unsaved_changes_can_discard() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = quitting(&path);
    host.handle_event(key(KeyCode::Right));
    host.handle_event(key(KeyCode::Enter));
    assert!(host.should_quit());
    assert_eq!(read(&path), "one\n");
}

#[test]
fn quitting_with_unsaved_changes_can_be_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    for cancel in [
        vec![KeyCode::Right, KeyCode::Right, KeyCode::Enter],
        vec![KeyCode::Esc],
    ] {
        let mut host = quitting(&path);
        for code in cancel {
            host.handle_event(key(code));
        }
        assert!(!host.should_quit());
        assert!(host.modal().is_none());
        assert_eq!(text(&host), "new one\n");
        assert_eq!(read(&path), "one\n");
    }
}

#[test]
fn quitting_a_new_file_with_text_saves_it_under_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.txt");
    let mut host = quitting(&path);
    host.handle_event(key(KeyCode::Enter));
    assert!(host.should_quit());
    assert_eq!(read(&path), "new ");
}

#[test]
fn a_failed_save_on_the_way_out_stays_open() {
    let dir = tempfile::tempdir().unwrap();
    // The parent of the new file is a file: it cannot be created.
    let blocker = file(&dir, "blocker", "x");
    let mut host = quitting(&blocker.join("new.txt"));
    host.handle_event(key(KeyCode::Enter));
    assert!(!host.should_quit());
    assert!(screen(&mut host).contains("Cannot save"));
    assert_eq!(text(&host), "new ");
}

#[test]
fn an_unmodified_buffer_follows_the_file_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = open(&path);
    std::fs::write(&path, "one\ntwo, written elsewhere\n").unwrap();
    watch_now(&mut host);
    assert!(host.modal().is_none());
    assert_eq!(text(&host), "one\ntwo, written elsewhere\n");
    assert!(screen(&mut host).contains("two, written elsewhere"));
}

/// Unsaved text, then the file rewritten by someone else.
fn conflict(path: &Path) -> Host<EditTool> {
    let mut host = open(path);
    type_text(&mut host, "mine ");
    std::fs::write(path, "theirs, and longer\n").unwrap();
    watch_now(&mut host);
    assert!(matches!(host.modal(), Some(ActiveModal::Choice(_))));
    let shown = screen(&mut host);
    for word in [CONFLICT_TITLE, BUTTON_RELOAD, BUTTON_KEEP] {
        assert!(shown.contains(word), "{word}: {shown}");
    }
    assert_eq!(text(&host), "mine one\n", "nothing is lost while asking");
    host
}

#[test]
fn a_modified_buffer_asks_and_can_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = conflict(&path);
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none());
    assert_eq!(text(&host), "theirs, and longer\n");
    assert!(!host.tool().editor().buffer_is_modified());
    // Asked once: the next look at the disk is quiet.
    watch_now(&mut host);
    assert!(host.modal().is_none());
}

#[test]
fn a_modified_buffer_asks_and_can_keep_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = conflict(&path);
    host.handle_event(key(KeyCode::Right));
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none());
    assert_eq!(text(&host), "mine one\n");
    assert_eq!(read(&path), "theirs, and longer\n");
    watch_now(&mut host);
    assert!(
        host.modal().is_none(),
        "not asked again for the same change"
    );
    // Having chosen "mine", saving writes it over theirs.
    host.handle_event(ctrl('s'));
    assert!(host.modal().is_none(), "{}", screen(&mut host));
    assert_eq!(read(&path), "mine one\n");
    assert!(!host.tool().editor().buffer_is_modified());
}

#[test]
fn a_second_outside_change_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = conflict(&path);
    host.handle_event(key(KeyCode::Right));
    host.handle_event(key(KeyCode::Enter));
    std::fs::write(&path, "theirs again, longer still\n").unwrap();
    watch_now(&mut host);
    assert!(matches!(host.modal(), Some(ActiveModal::Choice(_))));
    host.handle_event(key(KeyCode::Esc));
    // Not answered "keep": a plain save refuses to overwrite.
    host.handle_event(ctrl('s'));
    assert_eq!(read(&path), "theirs again, longer still\n");
}

#[test]
fn quitting_over_a_conflict_names_it_and_can_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = conflict(&path);
    host.handle_event(key(KeyCode::Esc));
    host.handle_event(ctrl('q'));
    let shown = screen(&mut host);
    assert!(shown.contains(BUTTON_OVERWRITE), "{shown}");
    host.handle_event(key(KeyCode::Enter));
    assert!(host.should_quit());
    assert_eq!(read(&path), "mine one\n");
}

#[test]
fn line_puts_the_cursor_and_the_view_there() {
    let dir = tempfile::tempdir().unwrap();
    let body: String = (1..=300).map(|n| format!("line number {n}\n")).collect();
    let path = file(&dir, "long.txt", &body);
    let options = EditOptions { line: Some(200) };
    let mut host = host_for(EditTool::open_with_link(&path, options, None).unwrap());
    let shown = screen(&mut host);
    assert!(shown.contains("line number 200"), "{shown}");
    assert!(shown.contains("200:1"), "{shown}");
    type_text(&mut host, "X");
    assert!(text(&host).contains("\nXline number 200\n"));

    // Past the end is the last line; zero is the first.
    let options = EditOptions { line: Some(9999) };
    let tool = EditTool::open_with_link(&path, options, None).unwrap();
    assert_eq!(tool.editor().cursor_line(), 300);
    let options = EditOptions { line: Some(0) };
    let tool = EditTool::open_with_link(&path, options, None).unwrap();
    assert_eq!(tool.editor().cursor_line(), 0);
}

#[test]
fn ctrl_g_goes_to_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let body: String = (1..=300).map(|n| format!("line number {n}\n")).collect();
    let mut host = open(&file(&dir, "long.txt", &body));
    host.handle_event(ctrl('g'));
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
    host.handle_event(Event::Paste("150:6".into()));
    host.handle_event(key(KeyCode::Enter));
    assert!(host.modal().is_none());
    assert!(screen(&mut host).contains("150:6"));
}

#[test]
fn find_shows_matches_and_replace_changes_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = open(&file(&dir, "notes.txt", "one two one\nthree one\n"));
    host.handle_event(ctrl('f'));
    type_text(&mut host, "one");
    let shown = screen(&mut host);
    assert_eq!(
        text(&host),
        "one two one\nthree one\n",
        "typing went to the bar"
    );
    assert!(shown.contains('3'), "{shown}");
    host.handle_event(key(KeyCode::Esc));

    host.handle_event(ctrl('h'));
    let shown = screen(&mut host);
    assert!(shown.to_lowercase().contains("replace"), "{shown}");
}

#[test]
fn copy_and_paste_go_through_the_clipboard() {
    termide_clipboard::use_fake_clipboard("");
    let dir = tempfile::tempdir().unwrap();
    let mut host = open(&file(&dir, "notes.txt", "word\n"));
    host.handle_event(Event::Key(KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT)));
    host.handle_event(ctrl('c'));
    assert_eq!(termide_clipboard::paste().as_deref(), Some("word"));
    host.handle_event(key(KeyCode::End));
    host.handle_event(ctrl('v'));
    assert_eq!(text(&host), "wordword\n");
    // Cut takes the selection out.
    host.handle_event(Event::Key(KeyEvent::new(
        KeyCode::Home,
        KeyModifiers::SHIFT,
    )));
    host.handle_event(ctrl('x'));
    assert_eq!(text(&host), "\n");
    assert_eq!(termide_clipboard::paste().as_deref(), Some("wordword"));
    // A terminal paste is typed text.
    host.handle_event(Event::Paste("pasted".into()));
    assert_eq!(text(&host), "pasted\n");
}

#[test]
fn language_server_and_debugger_actions_say_they_are_not_available() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "lib.rs", SOURCE);
    let config = {
        let mut config = Config::default();
        config.normalize();
        config
    };
    let keys = &config.editor.keybindings;
    for (name, binding, message) in [
        ("goto_definition", &keys.goto_definition, NO_LSP),
        ("find_references", &keys.find_references, NO_LSP),
        ("show_hover", &keys.show_hover, NO_LSP),
        ("trigger_completion", &keys.trigger_completion, NO_LSP),
        ("rename_symbol", &keys.rename_symbol, NO_LSP),
        ("code_action", &keys.code_action, NO_LSP),
        ("toggle_breakpoint", &keys.toggle_breakpoint, NO_DEBUG),
        ("start_debug", &keys.start_debug, NO_DEBUG),
    ] {
        let mut table = HotkeyTable::new();
        table.insert(name, binding);
        // Find the key bound to the action among the plausible ones.
        let mut candidates = Vec::new();
        for modifiers in [
            KeyModifiers::NONE,
            KeyModifiers::SHIFT,
            KeyModifiers::CONTROL,
            KeyModifiers::ALT,
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ] {
            for n in 1..=12 {
                candidates.push(KeyEvent::new(KeyCode::F(n), modifiers));
            }
            for c in " .\n".chars().chain('a'..='z') {
                let code = if c == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(c)
                };
                candidates.push(KeyEvent::new(code, modifiers));
            }
        }
        let Some(bound) = candidates.into_iter().find(|k| table.matches(name, k)) else {
            panic!("no key found for {name}: {binding:?}");
        };
        let mut host = open(&path);
        host.handle_event(Event::Key(bound));
        host.tick();
        let shown = screen(&mut host);
        assert!(shown.contains(message), "{name} ({bound:?}): {shown}");
        assert!(host.tool().editor().breakpoint_lines().is_empty());
        assert_eq!(text(&host), SOURCE, "{name} changed the text");
        assert!(!host.should_quit());
        assert!(host.modal().is_none());
    }
}

/// A stand-in for the `liska` executable that appends its arguments to a
/// log file next to it.
#[cfg(unix)]
fn fake_core(dir: &Path) -> (CoreLink, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("liska");
    let log = dir.join("liska.log");
    std::fs::write(
        &bin,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let link = CoreLink::from_values(Some(bin.into()), Some("pane-3".into())).unwrap();
    (link, log)
}

#[cfg(unix)]
#[test]
fn unsaved_state_is_reported_to_the_core_and_cleared_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let core = tempfile::tempdir().unwrap();
    let (link, log) = fake_core(core.path());
    let lines = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let path = file(&dir, "notes.txt", "one\n");
    let tool = EditTool::open_with_link(&path, EditOptions::default(), Some(link)).unwrap();
    let mut host = host_for(tool);
    host.tick();
    std::thread::sleep(crate::core_link::DIRTY_DEBOUNCE + Duration::from_millis(50));
    host.tick();
    assert!(lines().is_empty(), "a clean editor reports nothing");

    type_text(&mut host, "x");
    host.tick();
    assert!(lines().is_empty(), "not before the state has held a moment");
    tick_until(&mut host, |_| lines().len() == 1);
    assert_eq!(lines(), ["tool-state --pane pane-3 --dirty true"]);

    host.handle_event(ctrl('s'));
    tick_until(&mut host, |_| lines().len() == 2);
    assert_eq!(lines()[1], "tool-state --pane pane-3 --dirty false");

    type_text(&mut host, "y");
    tick_until(&mut host, |_| lines().len() == 3);
    drop(host);
    assert_eq!(
        lines()[2..],
        [
            "tool-state --pane pane-3 --dirty true",
            "tool-state --pane pane-3 --dirty false"
        ]
    );
}

#[cfg(unix)]
#[test]
fn a_clean_exit_still_reports_once() {
    let dir = tempfile::tempdir().unwrap();
    let core = tempfile::tempdir().unwrap();
    let (link, log) = fake_core(core.path());
    let path = file(&dir, "notes.txt", "one\n");
    drop(EditTool::open_with_link(&path, EditOptions::default(), Some(link)).unwrap());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "tool-state --pane pane-3 --dirty false\n"
    );
}

#[test]
fn a_stop_signal_quits_without_asking_or_saving() {
    let dir = tempfile::tempdir().unwrap();
    let path = file(&dir, "notes.txt", "one\n");
    let mut host = open(&path);
    type_text(&mut host, "unsaved ");
    // What the host's SIGTERM / SIGHUP handler does.
    let flag = host.stop_flag();
    host.tick();
    assert!(!host.should_quit());
    flag.store(true, std::sync::atomic::Ordering::Relaxed);
    host.tick();
    assert!(host.should_quit());
    assert!(host.modal().is_none());
    assert_eq!(read(&path), "one\n");
}

mod git {
    use super::*;
    use std::process::Command;

    fn git(repo: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// What a git command printed, for the plumbing that makes a commit by hand.
    fn git_out(repo: &Path, args: &[&str], input: &str) -> String {
        use std::io::Write;
        let mut child = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "git {args:?} failed");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn repo_with(name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        let path = file(&dir, name, text);
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-q", "-m", "first"]);
        (dir, path)
    }

    /// The gutter (line number and marker) of the row showing `needle`,
    /// without the digits: what differs between lines is the marking.
    fn gutter(host: &mut Host<EditTool>, needle: &str) -> Vec<(String, ratatui::style::Color)> {
        let buf = frame(host);
        let rows = rows(&buf);
        let y = rows
            .iter()
            .position(|row| row.contains(needle))
            .unwrap_or_else(|| panic!("{needle:?} not shown:\n{}", rows.join("\n")));
        let end = rows[y][..rows[y].find(needle).unwrap()].chars().count() as u16;
        (1..end)
            .map(|x| {
                let cell = &buf[(x, y as u16)];
                let symbol = cell.symbol();
                let symbol = if symbol.chars().all(|c| c.is_ascii_digit()) {
                    "#"
                } else {
                    symbol
                };
                (symbol.to_string(), cell.fg)
            })
            .collect()
    }

    #[test]
    fn changed_lines_are_marked_in_the_gutter() {
        let (_dir, path) = repo_with("notes.txt", "one\ntwo\nthree\n");
        let mut host = open(&path);
        settle(&mut host);
        // The cursor sits on the first line, so compare the other two.
        assert_eq!(gutter(&mut host, "two"), gutter(&mut host, "three"));
        // Change the second line; the marker follows after a pause.
        host.handle_event(key(KeyCode::Down));
        type_text(&mut host, "changed ");
        host.handle_event(key(KeyCode::Up));
        tick_until(&mut host, |host| {
            gutter(host, "changed two") != gutter(host, "three")
        });
        // Saved but not committed: still a change against HEAD.
        host.handle_event(ctrl('s'));
        settle(&mut host);
        assert_ne!(gutter(&mut host, "changed two"), gutter(&mut host, "three"));
    }

    #[test]
    fn a_commit_made_elsewhere_clears_the_markers() {
        let (dir, path) = repo_with("notes.txt", "one\ntwo\nthree\n");
        std::fs::write(&path, "one\nchanged two\nthree\n").unwrap();
        let mut host = open(&path);
        tick_until(&mut host, |host| {
            gutter(host, "three") != gutter(host, "changed two")
        });
        git(dir.path(), &["commit", "-q", "-am", "second"]);
        tick_until(&mut host, |host| {
            watch_now(host);
            gutter(host, "three") == gutter(host, "changed two")
        });
    }

    /// A commit made while the editor looks: git writes the index first and
    /// moves the branch afterwards. Here only the branch moves, as a look in
    /// between would see it; the markers still follow.
    #[test]
    fn a_branch_that_moves_alone_clears_the_markers() {
        let (dir, path) = repo_with("notes.txt", "one\ntwo\nthree\n");
        std::fs::write(&path, "one\nchanged two\nthree\n").unwrap();
        let mut host = open(&path);
        tick_until(&mut host, |host| {
            gutter(host, "three") != gutter(host, "changed two")
        });
        let repo = dir.path();
        let index = std::fs::read(repo.join(".git/index")).unwrap();
        let head = std::fs::read(repo.join(".git/HEAD")).unwrap();
        // A commit of the file as it is now, without touching the index or HEAD.
        let blob = git_out(repo, &["hash-object", "-w", "notes.txt"], "");
        let tree = git_out(
            repo,
            &["mktree"],
            &format!("100644 blob {blob}\tnotes.txt\n"),
        );
        let commit = git_out(
            repo,
            &["commit-tree", &tree, "-p", "HEAD", "-m", "second"],
            "",
        );
        git(repo, &["update-ref", "HEAD", &commit]);
        assert_eq!(std::fs::read(repo.join(".git/index")).unwrap(), index);
        assert_eq!(std::fs::read(repo.join(".git/HEAD")).unwrap(), head);
        tick_until(&mut host, |host| {
            watch_now(host);
            gutter(host, "three") == gutter(host, "changed two")
        });
    }

    /// A file opened through another name of its folder: a link here, a short
    /// name (`RUNNER~1`) on Windows. The repository is found under its real
    /// name; a commit in it still concerns the file.
    #[cfg(unix)]
    #[test]
    fn a_commit_is_noticed_through_a_linked_folder() {
        let (dir, path) = repo_with("notes.txt", "one\ntwo\nthree\n");
        std::fs::write(&path, "one\nchanged two\nthree\n").unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let link = elsewhere.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        let mut host = open(&link.join("notes.txt"));
        tick_until(&mut host, |host| {
            gutter(host, "three") != gutter(host, "changed two")
        });
        git(dir.path(), &["commit", "-q", "-am", "second"]);
        tick_until(&mut host, |host| {
            watch_now(host);
            gutter(host, "three") == gutter(host, "changed two")
        });
    }

    /// SPEC 7: opening a file must never run code from its folder. The
    /// editor reads HEAD and the index for the change markers and runs
    /// `git blame`; a repository whose own configuration names programs for
    /// git to run must get none of them run.
    #[cfg(unix)]
    #[test]
    fn opening_a_file_in_a_hostile_repository_runs_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = repo_with("a.txt", "one\ntwo\nthree\n");
        let repo = dir.path();
        let outside = tempfile::tempdir().unwrap();
        let marker = outside.path().join("ran");
        let program = outside.path().join("program.sh");
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho \"$0 $*\" >> '{}'\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let program = program.to_str().unwrap();
        let hooks = outside.path().join("hooks");
        std::fs::create_dir(&hooks).unwrap();
        for dir in [hooks.clone(), repo.join(".git/hooks")] {
            for hook in [
                "post-index-change",
                "pre-commit",
                "post-checkout",
                "reference-transaction",
            ] {
                std::fs::copy(program, dir.join(hook)).unwrap();
            }
        }
        std::fs::write(repo.join(".gitattributes"), "*.txt diff=mine filter=mine\n").unwrap();
        for (key, value) in [
            ("core.fsmonitor", program),
            ("core.hooksPath", hooks.to_str().unwrap()),
            ("core.pager", program),
            ("core.editor", program),
            ("diff.external", program),
            ("diff.mine.textconv", program),
            ("diff.mine.command", program),
            ("filter.mine.clean", program),
            ("filter.mine.smudge", program),
            ("gpg.program", program),
            ("log.showSignature", "true"),
        ] {
            git(repo, &["config", key, value]);
        }
        std::fs::write(&path, "one\nchanged\nthree\n").unwrap();

        // The set-up is hostile for real: plain git does run the program.
        let plain = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(plain.status.success());
        assert!(
            marker.exists(),
            "plain git ran nothing: the test proves nothing"
        );
        std::fs::remove_file(&marker).unwrap();
        let ran = || std::fs::read_to_string(&marker).unwrap_or_default();

        // Open, let the markers and the blame load, edit, save, stage and
        // unstage the change under the cursor, reload: everything the
        // editor does with git.
        let mut host = open(&path);
        tick_until(&mut host, |host| {
            gutter(host, "three") != gutter(host, "changed")
        });
        settle(&mut host);
        assert_eq!(ran(), "", "opening ran a program of the repository's");
        host.handle_event(key(KeyCode::Down));
        type_text(&mut host, "again ");
        settle(&mut host);
        host.handle_event(ctrl('s'));
        assert_eq!(read(&path), "one\nagain changed\nthree\n");
        settle(&mut host);
        for action in [
            termide_panel_editor::STAGE_CHANGE_ACTION,
            termide_panel_editor::UNSTAGE_CHANGE_ACTION,
        ] {
            host.tool_mut().editor_mut().handle_status_action(action);
            settle(&mut host);
        }
        std::fs::write(&path, "one\nrewritten elsewhere\nthree\n").unwrap();
        watch_now(&mut host);
        assert_eq!(text(&host), "one\nrewritten elsewhere\nthree\n");
        settle(&mut host);
        assert_eq!(ran(), "", "the editor ran a program of the repository's");
        drop(host);
        assert_eq!(ran(), "");
    }
}
