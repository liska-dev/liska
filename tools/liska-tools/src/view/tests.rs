//! The viewer through the host, on real files in a temporary directory.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::*;
use crate::host::{Host, HostOptions};

const AREA: Rect = Rect::new(0, 0, 80, 24);

const DOC: &str = "\
# Title

Some *text* and a [local link](other.md), a [web link](https://example.com/x)
and a [source link](src/lib.rs).

- first item
- second item

| Name | Value |
|------|-------|
| a    | 1     |

```rust
fn main() { let x = 1; }
```
";

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("doc.md"), DOC).unwrap();
    std::fs::write(dir.path().join("other.md"), "# Other page\n\nhello there\n").unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src/lib.rs"),
        "// a comment\npub fn answer() -> u32 {\n\t42\n}\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("notes.txt"), "plain words\nsecond line\n").unwrap();
    dir
}

fn open(path: &Path, readonly_hint: bool) -> Host<ViewTool> {
    let tool = ViewTool::open(path, ViewOptions { readonly_hint }).unwrap();
    Host::new(tool, &HostOptions { theme: None })
}

fn frame(host: &mut Host<ViewTool>) -> Buffer {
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

fn screen(host: &mut Host<ViewTool>) -> String {
    rows(&frame(host)).join("\n")
}

/// The first cell where `needle` starts.
fn find(buf: &Buffer, needle: &str) -> (u16, u16) {
    for (y, row) in rows(buf).iter().enumerate() {
        if let Some(at) = row.find(needle) {
            let x = row[..at].chars().count();
            return (x as u16, y as u16);
        }
    }
    panic!("{needle:?} is not on screen:\n{}", rows(buf).join("\n"));
}

fn key(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn ctrl(c: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL))
}

fn click(host: &mut Host<ViewTool>, at: (u16, u16)) {
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        host.handle_event(Event::Mouse(MouseEvent {
            kind,
            column: at.0,
            row: at.1,
            modifiers: KeyModifiers::NONE,
        }));
    }
}

/// Wait out the watch interval, then tick.
fn tick_after_watch_interval(host: &mut Host<ViewTool>) {
    std::thread::sleep(WATCH_EVERY + Duration::from_millis(30));
    host.tick();
}

#[test]
fn markdown_is_rendered_with_headings_lists_tables_links_and_code() {
    let dir = fixture();
    let mut host = open(&dir.path().join("doc.md"), false);
    let buf = frame(&mut host);
    let shown = rows(&buf).join("\n");
    assert!(rows(&buf)[0].contains("doc.md"), "{shown}");
    // termide keeps the `#` of a heading and sets it apart by style.
    let heading = buf[find(&buf, "Title")].style();
    let body = buf[find(&buf, "Some")].style();
    assert_ne!(heading, body, "the heading is styled");
    assert!(shown.contains("• first item"), "{shown}");
    assert!(!shown.contains("- first item"), "{shown}");
    assert!(!shown.contains("*text*"), "{shown}");
    assert!(
        shown.contains("local link") && !shown.contains("(other.md)"),
        "{shown}"
    );
    // The table is drawn with box characters, not pipes and dashes.
    assert!(!shown.contains("|------|"), "{shown}");
    assert!(shown.contains("Name") && shown.contains("Value"), "{shown}");
    // The code block keeps its text and `fn` takes the keyword colour.
    assert!(!shown.contains("```"), "{shown}");
    let (x, y) = find(&buf, "fn main()");
    let keyword = buf[(x, y)].fg;
    let plain = buf[find(&buf, "Some")].fg;
    assert!(matches!(keyword, Color::Rgb(..)), "{keyword:?}");
    assert_ne!(keyword, plain, "`fn` is highlighted");
}

#[test]
fn a_source_file_is_numbered_highlighted_text() {
    let dir = fixture();
    let mut host = open(&dir.path().join("src/lib.rs"), false);
    let buf = frame(&mut host);
    let shown = rows(&buf);
    assert!(shown[1].starts_with("│1 // a comment"), "{}", shown[1]);
    assert!(
        shown[2].starts_with("│2 pub fn answer() -> u32 {"),
        "{}",
        shown[2]
    );
    // The tab is expanded.
    assert!(shown[3].starts_with("│3     42"), "{}", shown[3]);
    let comment = buf[find(&buf, "// a comment")].fg;
    let keyword = buf[find(&buf, "pub fn")].fg;
    let number = buf[find(&buf, "42")].fg;
    assert_ne!(comment, keyword);
    assert_ne!(keyword, number);
    assert!(shown[23].ends_with(" 1/4 ─╯"), "{}", shown[23]);
}

#[test]
fn a_file_of_no_known_language_is_plain_text() {
    let dir = fixture();
    let mut host = open(&dir.path().join("notes.txt"), false);
    let shown = rows(&frame(&mut host));
    assert!(shown[1].starts_with("│1 plain words"), "{}", shown[1]);
    assert!(shown[2].starts_with("│2 second line"), "{}", shown[2]);
}

#[test]
fn long_lines_wrap_under_the_gutter() {
    let dir = fixture();
    let path = dir.path().join("long.txt");
    std::fs::write(&path, format!("{}\nend\n", "abcdefghij".repeat(10))).unwrap();
    let mut host = open(&path, false);
    let shown = rows(&frame(&mut host));
    assert!(shown[1].starts_with("│1 abcdefghij"), "{}", shown[1]);
    assert!(shown[2].starts_with("│  "), "{}", shown[2]);
    assert!(shown[2].contains("abcdefghij"), "{}", shown[2]);
    assert!(shown[3].starts_with("│2 end"), "{}", shown[3]);
}

#[test]
fn the_readonly_hint_shows_only_when_asked_for() {
    let dir = fixture();
    let path = dir.path().join("doc.md");
    assert!(!screen(&mut open(&path, false)).contains("read-only"));
    let shown = screen(&mut open(&path, true));
    let last = shown.lines().last().unwrap();
    assert!(
        last.contains("read-only · set `editor` in config to edit"),
        "{last}"
    );
}

#[test]
fn the_file_is_reloaded_when_it_changes_on_disk() {
    let dir = fixture();
    let path = dir.path().join("doc.md");
    let mut host = open(&path, false);
    assert!(screen(&mut host).contains("Title"));

    host.tick();
    assert!(!host.is_dirty(), "nothing changed, nothing to draw");

    std::fs::write(&path, "# Rewritten\n\nnew body, longer than before\n").unwrap();
    tick_after_watch_interval(&mut host);
    assert!(host.is_dirty());
    let shown = screen(&mut host);
    assert!(
        shown.contains("Rewritten") && !shown.contains("Title"),
        "{shown}"
    );

    // Replaced by rename, as editors save.
    let tmp = dir.path().join("doc.md.tmp");
    std::fs::write(&tmp, "# Renamed in\n").unwrap();
    std::fs::rename(&tmp, &path).unwrap();
    tick_after_watch_interval(&mut host);
    assert!(screen(&mut host).contains("Renamed in"));

    // Deleted, then back.
    std::fs::remove_file(&path).unwrap();
    tick_after_watch_interval(&mut host);
    assert!(!screen(&mut host).contains("Renamed in"));
    std::fs::write(&path, "# Back again\n").unwrap();
    tick_after_watch_interval(&mut host);
    assert!(screen(&mut host).contains("Back again"));
}

#[test]
fn a_source_file_is_reloaded_too() {
    let dir = fixture();
    let path = dir.path().join("notes.txt");
    let mut host = open(&path, false);
    screen(&mut host);
    std::fs::write(&path, "all new\n").unwrap();
    tick_after_watch_interval(&mut host);
    assert!(screen(&mut host).contains("1 all new"));
}

#[test]
fn clicking_a_local_link_opens_it_here_and_backspace_returns() {
    let dir = fixture();
    let mut host = open(&dir.path().join("doc.md"), false);
    let buf = frame(&mut host);
    click(&mut host, find(&buf, "local link"));
    let shown = screen(&mut host);
    assert!(
        shown.contains("Other page") && shown.contains("hello there"),
        "{shown}"
    );
    assert!(
        shown.lines().next().unwrap().contains("other.md"),
        "{shown}"
    );
    assert_eq!(host.tool().path(), dir.path().join("other.md"));

    host.handle_event(key(KeyCode::Backspace));
    let shown = screen(&mut host);
    assert!(
        shown.contains("Title") && shown.contains("local link"),
        "{shown}"
    );
    // Nothing further back: the key does nothing.
    host.handle_event(key(KeyCode::Backspace));
    assert!(screen(&mut host).contains("Title"));
}

#[test]
fn a_link_to_a_source_file_opens_as_text_and_enter_follows_links_too() {
    let dir = fixture();
    let mut host = open(&dir.path().join("doc.md"), false);
    let buf = frame(&mut host);
    // Put the cursor on the link with a click on the plain text before it,
    // then walk onto it: Enter follows the link under the cursor.
    let at = find(&buf, "source link");
    let tool = host.tool_mut();
    let area = tool.view().last_area;
    let (line, col) = (
        tool.view().top + usize::from(at.1 - area.y),
        usize::from(at.0 - area.x),
    );
    tool.doc.viewer_mut().view_mut().cursor = (line, col);
    host.handle_event(key(KeyCode::Enter));
    let shown = rows(&frame(&mut host));
    assert!(shown[1].starts_with("│1 // a comment"), "{}", shown[1]);
    assert_eq!(host.tool().path(), dir.path().join("src/lib.rs"));
}

#[test]
fn a_web_link_is_named_but_not_opened() {
    let dir = fixture();
    let mut host = open(&dir.path().join("doc.md"), false);
    let buf = frame(&mut host);
    click(&mut host, find(&buf, "web link"));
    let shown = screen(&mut host);
    assert!(shown.contains("Title"), "still on the same page");
    let last = shown.lines().last().unwrap();
    assert!(
        last.contains("not opened (external link): https://example.com/x"),
        "{last}"
    );
    assert_eq!(host.tool().path(), dir.path().join("doc.md"));
}

#[test]
fn a_link_to_a_missing_file_or_a_directory_keeps_the_page() {
    let dir = fixture();
    let path = dir.path().join("links.md");
    std::fs::write(&path, "[gone](nowhere.md) and [folder](src)\n").unwrap();
    let mut host = open(&path, false);
    let buf = frame(&mut host);
    click(&mut host, find(&buf, "gone"));
    let shown = screen(&mut host);
    assert!(
        shown.lines().last().unwrap().contains("nowhere.md"),
        "{shown}"
    );
    let buf = frame(&mut host);
    click(&mut host, find(&buf, "folder"));
    let shown = screen(&mut host);
    assert!(
        shown.lines().last().unwrap().contains("is a directory"),
        "{shown}"
    );
    assert_eq!(host.tool().path(), path);
}

#[test]
fn the_find_bar_takes_q_and_finds_matches() {
    let dir = fixture();
    let mut host = open(&dir.path().join("doc.md"), false);
    screen(&mut host);
    host.handle_event(ctrl('f'));
    assert!(host.tool().view().find_bar.is_some());
    for c in "qitem".chars() {
        host.handle_event(key(KeyCode::Char(c)));
    }
    assert!(!host.should_quit(), "q is typed into the find bar");
    assert!(
        host.tool().view().matches.is_empty(),
        "nothing reads `qitem`"
    );
    for _ in 0..5 {
        host.handle_event(key(KeyCode::Backspace));
    }
    for c in "item".chars() {
        host.handle_event(key(KeyCode::Char(c)));
    }
    assert_eq!(host.tool().view().matches.len(), 2);
    let buf = frame(&mut host);
    // A match is drawn on the warning colour.
    let (x, y) = find(&buf, "item");
    assert_ne!(buf[(x, y)].bg, buf[find(&buf, "Some")].bg);

    host.handle_event(key(KeyCode::Esc));
    assert!(host.tool().view().find_bar.is_none());
    host.handle_event(key(KeyCode::Char('q')));
    assert!(host.should_quit());
}

#[test]
fn ctrl_c_quits_unless_there_is_a_selection_to_copy() {
    let dir = fixture();
    let mut host = open(&dir.path().join("notes.txt"), false);
    screen(&mut host);
    termide_clipboard::use_fake_clipboard("");
    host.handle_event(Event::Key(KeyEvent::new(
        KeyCode::Right,
        KeyModifiers::SHIFT,
    )));
    host.handle_event(ctrl('c'));
    assert!(!host.should_quit(), "copied instead");
    host.handle_event(key(KeyCode::Esc));
    host.handle_event(ctrl('c'));
    assert!(host.should_quit());
}

#[test]
fn markdown_toggles_to_its_source_and_back() {
    let dir = fixture();
    let mut host = open(&dir.path().join("doc.md"), false);
    assert!(!screen(&mut host).contains("- first item"));
    host.tool_mut().on_event(
        PanelEvent::SwapActiveToText(PathBuf::new()),
        &mut HostCtx::default(),
    );
    let shown = rows(&frame(&mut host));
    assert!(shown[1].contains(" 1 # Title"), "{}", shown[1]);
    assert!(shown.join("\n").contains("- first item"));
    host.tool_mut().on_event(
        PanelEvent::SwapActiveToText(PathBuf::new()),
        &mut HostCtx::default(),
    );
    assert!(!screen(&mut host).contains("- first item"));
}

#[test]
fn what_cannot_be_viewed_is_refused_up_front() {
    let dir = fixture();
    let options = || ViewOptions {
        readonly_hint: false,
    };
    let err = |p: &Path| ViewTool::open(p, options()).err().unwrap().to_string();
    assert!(err(&dir.path().join("missing.md")).contains("missing.md"));
    assert!(err(dir.path()).contains("is a directory"));
}

#[test]
fn a_file_that_is_not_text_shows_an_error_instead_of_content() {
    let dir = fixture();
    let path = dir.path().join("blob.bin");
    std::fs::write(&path, [0xffu8, 0xfe, 0x00, 0x80]).unwrap();
    let mut host = open(&path, false);
    let shown = screen(&mut host);
    assert!(shown.contains("UTF-8"), "{shown}");
}

#[test]
fn text_layout_units() {
    assert_eq!(expand_tabs("\ta\tb"), "    a   b");
    assert_eq!(
        expand_tabs("a\u{1b}[0m"),
        "a[0m",
        "escape bytes are dropped"
    );
    let style = Style::default();
    let rows = wrap_row(vec![("abcdef".into(), style), ("gh".into(), style)], 4);
    let text: Vec<String> = rows
        .iter()
        .map(|r| r.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert_eq!(text, ["abcd", "efgh"]);
    assert_eq!(wrap_row(vec![], 4).len(), 1, "an empty line is still a row");
    // A wide character that does not fit moves whole to the next row.
    let rows = wrap_row(vec![("a日本".into(), style)], 3);
    assert_eq!(rows.len(), 2);
    assert!(is_markdown(Path::new("A.MD")) && !is_markdown(Path::new("a.rs")));
}
