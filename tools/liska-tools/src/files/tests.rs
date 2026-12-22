//! The file manager through the host, on throwaway directories.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use termide_modal::ActiveModal;

use super::*;
use crate::host::{Host, HostOptions};

const AREA: Rect = Rect::new(0, 0, 100, 30);

type FilesHost = Host<FilesTool>;

/// A core CLI that records the arguments of each call, one per line, in
/// `calls.txt` beside it.
#[cfg(unix)]
fn fake_core(dir: &Path) -> CoreLink {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("liska");
    let log = dir.join("calls.txt");
    fs::write(
        &bin,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    CoreLink {
        bin,
        pane: "7".into(),
    }
}

/// A host on `dir` whose "core" is a program every system has that takes any
/// arguments and does nothing with them. The tool records what it asked for.
fn open(dir: &Path) -> FilesHost {
    let mut tool = FilesTool::open(Some(dir)).unwrap();
    tool.set_core(Some(CoreLink {
        bin: PathBuf::from(if cfg!(windows) { "where.exe" } else { "true" }),
        pane: "1".into(),
    }));
    let mut host = Host::new(tool, &HostOptions { theme: None });
    // On a busy machine the first listing can miss the tool's own wait.
    settle(&mut host);
    frame(&mut host);
    host
}

fn frame(host: &mut FilesHost) -> Buffer {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    buf
}

fn text(buf: &Buffer) -> String {
    (0..AREA.height)
        .map(|y| {
            (0..AREA.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn screen(host: &mut FilesHost) -> String {
    text(&frame(host))
}

fn key_with(host: &mut FilesHost, code: KeyCode, modifiers: KeyModifiers) {
    host.handle_event(Event::Key(KeyEvent::new(code, modifiers)));
}

fn key(host: &mut FilesHost, code: KeyCode) {
    key_with(host, code, KeyModifiers::NONE);
}

fn paste(host: &mut FilesHost, text: &str) {
    host.handle_event(Event::Paste(text.to_string()));
}

/// Replace what an input dialog holds with `text`.
fn retype(host: &mut FilesHost, text: &str) {
    for _ in 0..200 {
        key(host, KeyCode::Backspace);
    }
    paste(host, text);
}

/// Tick until `done` holds; panics with the screen after five seconds.
fn pump(host: &mut FilesHost, what: &str, mut done: impl FnMut(&mut FilesHost) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        host.tick();
        if done(host) {
            return;
        }
        if Instant::now() > deadline {
            panic!("timed out waiting for {what}:\n{}", screen(host));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_screen(host: &mut FilesHost, needle: &str) {
    pump(host, needle, |host| screen(host).contains(needle));
}

/// Tick until no operation runs and the folder has been read again.
fn settle(host: &mut FilesHost) {
    pump(host, "the operation to end", |host| {
        !host.tool().is_busy() && host.tool().is_listed()
    });
}

fn under_cursor(host: &FilesHost) -> Option<PathBuf> {
    host.tool().file_manager().command_context().file
}

/// Put the cursor on `path`, an entry of the directory shown.
fn select(host: &mut FilesHost, path: &Path) {
    let path = dunce::canonicalize(path.parent().unwrap())
        .unwrap()
        .join(path.file_name().unwrap());
    host.tool_mut().file_manager_mut().navigate_to_file(&path);
    pump(host, "the cursor", |host| {
        under_cursor(host).as_deref() == Some(path.as_path())
    });
}

fn modal_text(host: &mut FilesHost) -> String {
    assert!(host.modal().is_some(), "no dialog:\n{}", screen(host));
    screen(host)
}

/// A folder for one test. On Windows it is deleted on a thread of its own:
/// deleting it while the file manager's background work still reads it can
/// block for good there (future-feature.md, known faults), and a test must not
/// wait for that.
struct TestDir(Option<tempfile::TempDir>);

impl TestDir {
    fn path(&self) -> &Path {
        self.0.as_ref().expect("until dropped").path()
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let dir = self.0.take();
        if cfg!(windows) {
            std::thread::spawn(move || drop(dir));
        }
    }
}

fn test_dir() -> TestDir {
    TestDir(Some(tempfile::tempdir().unwrap()))
}

fn fixture() -> TestDir {
    let dir = test_dir();
    let root = dir.path();
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join("docs/guide.md"), "# Guide\n").unwrap();
    fs::create_dir(root.join("empty")).unwrap();
    fs::write(root.join("alpha.txt"), "alpha\n").unwrap();
    fs::write(root.join("beta.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join("notes.md"), "# Notes\n").unwrap();
    dir
}

// --------------------------------------------------------------------
// Browsing and opening
// --------------------------------------------------------------------

#[test]
fn listing_shows_the_folder() {
    let dir = fixture();
    let mut host = open(dir.path());
    let screen = screen(&mut host);
    for name in ["docs", "empty", "alpha.txt", "beta.rs", "notes.md"] {
        assert!(screen.contains(name), "{name} missing:\n{screen}");
    }
    let leaf = dir.path().file_name().unwrap().to_str().unwrap();
    assert!(screen.lines().next().unwrap().contains(leaf), "{screen}");
    assert!(screen.contains("f5 copy"), "{screen}");
}

#[test]
fn open_refuses_what_is_not_a_folder() {
    let dir = fixture();
    assert!(FilesTool::open(Some(&dir.path().join("alpha.txt"))).is_err());
    assert!(FilesTool::open(Some(&dir.path().join("missing"))).is_err());
}

#[test]
fn enter_on_a_folder_goes_in_and_backspace_comes_back() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("docs"));
    key(&mut host, KeyCode::Enter);
    wait_screen(&mut host, "guide.md");
    let inside = screen(&mut host);
    assert!(!inside.contains("alpha.txt"), "{inside}");
    assert!(host.tool().opened().is_empty());

    key(&mut host, KeyCode::Backspace);
    wait_screen(&mut host, "alpha.txt");
    // Back on the folder it came out of.
    pump(&mut host, "the cursor on docs", |host| {
        under_cursor(host).is_some_and(|p| p.ends_with("docs"))
    });
}

#[test]
fn enter_asks_for_an_edit_and_the_view_key_for_a_preview() {
    let dir = fixture();
    let mut host = open(dir.path());
    let notes = dunce::canonicalize(dir.path()).unwrap().join("notes.md");
    select(&mut host, &notes);

    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::F(3));
    key(&mut host, KeyCode::F(4));
    let opened = host.tool().opened();
    assert_eq!(
        opened,
        [
            OpenRequest::new(&notes, OpenKind::Edit),
            OpenRequest::new(&notes, OpenKind::Preview),
            OpenRequest::new(&notes, OpenKind::Edit),
        ]
    );
    // Inside Liska the tool stays up.
    assert!(!host.should_quit());
}

#[cfg(unix)]
#[test]
fn opening_runs_the_core_cli_as_the_contract_says() {
    let dir = fixture();
    let bin_dir = test_dir();
    let mut host = open(dir.path());
    host.tool_mut().set_core(Some(fake_core(bin_dir.path())));
    let alpha = dunce::canonicalize(dir.path()).unwrap().join("alpha.txt");
    select(&mut host, &alpha);
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::F(3));

    let log = bin_dir.path().join("calls.txt");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut calls = String::new();
    while Instant::now() < deadline {
        calls = fs::read_to_string(&log).unwrap_or_default();
        if calls.lines().count() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut lines: Vec<&str> = calls.lines().collect();
    lines.sort();
    assert_eq!(
        lines,
        [
            format!("open --from-pane 7 --kind edit {}", alpha.display()),
            format!("open --from-pane 7 --kind preview {}", alpha.display()),
        ]
    );
}

#[test]
fn outside_liska_opening_quits_to_be_replaced() {
    let dir = fixture();
    let mut host = open(dir.path());
    host.tool_mut().set_core(None);
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(3));
    assert!(host.should_quit());
    let pending = core_link::take_pending().expect("a replacement command");
    assert_eq!(pending[0], "view");
}

#[cfg(unix)]
#[test]
fn enter_on_a_program_opens_it_and_never_runs_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = fixture();
    let marker = dir.path().join("RAN");
    let program = dir.path().join("tool");
    // No extension and not text: termide would run this in a terminal.
    let mut body = format!("#!/bin/sh\ntouch '{}'\n", marker.display()).into_bytes();
    body.extend_from_slice(&[0, 1, 2, 0, 0xff]);
    fs::write(&program, body).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();

    let mut host = open(dir.path());
    select(&mut host, &program);
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::F(3));
    let kinds: Vec<OpenKind> = host.tool().opened().iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [OpenKind::Edit, OpenKind::Preview]);
    std::thread::sleep(Duration::from_millis(100));
    assert!(!marker.exists(), "the program was run");
}

#[test]
fn the_system_application_key_is_switched_off() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::Char('o'));
    assert!(host.tool().opened().is_empty());
    let screen = screen(&mut host);
    assert!(screen.contains(NOT_AVAILABLE), "{screen}");
}

#[test]
fn remote_locations_are_refused() {
    let dir = fixture();
    let mut host = open(dir.path());
    for url in [
        "sftp://user@example.invalid/home",
        "ftp://example.invalid/",
        "smb://example.invalid/share",
        "nfs://example.invalid/export",
    ] {
        key_with(&mut host, KeyCode::Char('g'), KeyModifiers::CONTROL);
        assert!(
            matches!(host.modal(), Some(ActiveModal::Input(_))),
            "go-to prompt"
        );
        retype(&mut host, url);
        key(&mut host, KeyCode::Enter);
        let shown = modal_text(&mut host);
        assert!(shown.contains(NOT_AVAILABLE), "{url}:\n{shown}");
        key(&mut host, KeyCode::Enter);
        assert!(host.modal().is_none());
        assert!(!host.tool().file_manager().is_remote());
    }
    // The bookmarks and connections list.
    key_with(&mut host, KeyCode::Char('\\'), KeyModifiers::CONTROL);
    assert!(host.modal().is_none());
    let screen = screen(&mut host);
    assert!(screen.contains(NOT_AVAILABLE), "{screen}");
    assert!(screen.contains("alpha.txt"));
}

#[test]
fn go_to_path_moves_to_a_local_folder() {
    let dir = fixture();
    let mut host = open(dir.path());
    key_with(&mut host, KeyCode::Char('g'), KeyModifiers::CONTROL);
    retype(&mut host, "docs");
    key(&mut host, KeyCode::Enter);
    wait_screen(&mut host, "guide.md");
    assert!(host
        .tool()
        .file_manager()
        .get_current_directory()
        .ends_with("docs"));
}

#[test]
fn pack_and_unpack_say_not_available() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::Char('p'));
    let shown = modal_text(&mut host);
    assert!(shown.contains(NOT_AVAILABLE), "{shown}");
    key(&mut host, KeyCode::Enter);
    assert!(host.modal().is_none());
}

#[cfg(unix)]
#[test]
fn an_archive_is_browsed_like_a_folder() {
    let dir = fixture();
    let made = std::process::Command::new("tar")
        .args(["-cf", "bundle.tar", "docs", "alpha.txt"])
        .current_dir(dir.path())
        .status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("skipped: no tar");
        return;
    }
    fs::remove_dir_all(dir.path().join("docs")).unwrap();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("bundle.tar"));
    key(&mut host, KeyCode::Enter);
    pump(&mut host, "the archive listing", |host| {
        host.tool().file_manager().is_remote() && screen(host).contains("docs")
    });
    assert!(host.tool().opened().is_empty());
    // Archives are read-only: creating inside is refused by the panel.
    key(&mut host, KeyCode::F(7));
    assert!(host.modal().is_some());
    key(&mut host, KeyCode::Enter);
    // Copying out is outside Liska's scope.
    key(&mut host, KeyCode::Down);
    key(&mut host, KeyCode::F(5));
    let shown = modal_text(&mut host);
    assert!(shown.contains(NOT_AVAILABLE), "{shown}");
}

// --------------------------------------------------------------------
// Git
// --------------------------------------------------------------------

#[cfg(unix)]
mod git {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    /// `git` with the user's and the system's configuration out of the way.
    fn git(dir: &Path) -> Command {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        cmd
    }

    fn run(dir: &Path, args: &[&str]) {
        assert!(
            git(dir).args(args).status().unwrap().success(),
            "git {args:?}"
        );
    }

    /// A repository with one committed file changed, one committed file
    /// untouched and one file never added.
    fn repo() -> TestDir {
        let dir = test_dir();
        let root = dir.path();
        run(root, &["init", "-q"]);
        fs::write(root.join("changed.txt"), "one\n").unwrap();
        fs::write(root.join("same.txt"), "one\n").unwrap();
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "first"]);
        fs::write(root.join("changed.txt"), "two\n").unwrap();
        fs::write(root.join("fresh.txt"), "new\n").unwrap();
        dir
    }

    /// Point everything in the repository's config that names a program at
    /// a script that leaves `marker` behind.
    fn make_hostile(root: &Path, marker: &Path) {
        let script = root.join(".git/evil.sh");
        fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let hooks = root.join(".git/evil-hooks");
        fs::create_dir(&hooks).unwrap();
        for hook in [
            "post-index-change",
            "pre-commit",
            "post-checkout",
            "reference-transaction",
        ] {
            fs::copy(&script, hooks.join(hook)).unwrap();
        }
        let mut config = fs::read_to_string(root.join(".git/config")).unwrap();
        config.push_str(&format!(
            "[core]\n\tfsmonitor = {script}\n\thooksPath = {hooks}\n\tpager = {script}\n\
             [diff]\n\texternal = {script}\n",
            script = script.display(),
            hooks = hooks.display(),
        ));
        fs::write(root.join(".git/config"), config).unwrap();
    }

    fn fg_of(buf: &Buffer, name: &str) -> ratatui::style::Color {
        let screen = text(buf);
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(name))
            .unwrap_or_else(|| panic!("{name} not on screen:\n{screen}"));
        let x = line[..line.find(name).unwrap()].chars().count();
        buf[(x as u16, y as u16)].fg
    }

    fn wait_for_git(host: &mut FilesHost) {
        pump(host, "git status", |host| {
            let fm = host.tool().file_manager();
            fm.git_root().is_some() && !fm.is_git_status_loading()
        });
    }

    #[test]
    fn entries_carry_git_status_marks() {
        let dir = repo();
        let mut host = open(dir.path());
        wait_for_git(&mut host);
        let theme = termide_theme::Theme::get_by_name("default");
        pump(&mut host, "the marks", |host| {
            fg_of(&frame(host), "changed.txt") == theme.warning
        });
        let buf = frame(&mut host);
        assert_eq!(fg_of(&buf, "changed.txt"), theme.warning);
        assert_eq!(fg_of(&buf, "fresh.txt"), theme.success);
        assert_eq!(fg_of(&buf, "same.txt"), theme.fg);
    }

    /// SPEC 7: browsing a folder must never execute code from it.
    #[test]
    fn browsing_a_hostile_repository_runs_nothing_from_it() {
        // The fixture bites: plain git in a copy of it leaves the marker.
        let control = repo();
        let control_marker = control.path().join("MARKER");
        make_hostile(control.path(), &control_marker);
        let _ = git(control.path()).args(["status"]).status();
        assert!(
            control_marker.exists(),
            "the hostile configuration did not fire under plain git; the test proves nothing"
        );

        let dir = repo();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/inner.txt"), "x\n").unwrap();
        let outside = test_dir();
        let marker = outside.path().join("MARKER");
        make_hostile(dir.path(), &marker);

        // Open it, let the status marks load, look at an entry's details,
        // go into a subfolder and back, and let the watcher see a change.
        let mut host = open(dir.path());
        wait_for_git(&mut host);
        let theme = termide_theme::Theme::get_by_name("default");
        pump(&mut host, "the marks", |host| {
            fg_of(&frame(host), "changed.txt") == theme.warning
        });
        select(&mut host, &dir.path().join("changed.txt"));
        key(&mut host, KeyCode::F(12));
        assert!(host.modal().is_some(), "file info");
        let until = Instant::now() + Duration::from_millis(400);
        pump(&mut host, "the git lines", |_| Instant::now() > until);
        key(&mut host, KeyCode::Esc);
        select(&mut host, &dir.path().join("sub"));
        key(&mut host, KeyCode::Enter);
        wait_screen(&mut host, "inner.txt");
        wait_for_git(&mut host);
        key(&mut host, KeyCode::Backspace);
        wait_screen(&mut host, "changed.txt");
        fs::write(dir.path().join("later.txt"), "late\n").unwrap();
        wait_screen(&mut host, "later.txt");
        wait_for_git(&mut host);
        key_with(&mut host, KeyCode::Char('r'), KeyModifiers::CONTROL);
        let until = Instant::now() + Duration::from_millis(400);
        pump(&mut host, "a refresh", |_| Instant::now() > until);
        wait_for_git(&mut host);

        assert!(
            !marker.exists(),
            "a program named by the repository's configuration was run"
        );
        // And the marks were really read, by git, in that repository.
        assert_eq!(fg_of(&frame(&mut host), "changed.txt"), theme.warning);
    }
}

// --------------------------------------------------------------------
// Create, rename, delete
// --------------------------------------------------------------------

#[test]
fn a_new_file_and_a_new_folder_appear_in_the_listing() {
    let dir = fixture();
    let mut host = open(dir.path());

    key_with(&mut host, KeyCode::Char('n'), KeyModifiers::CONTROL);
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
    paste(&mut host, "fresh.txt");
    key(&mut host, KeyCode::Enter);
    assert!(host.modal().is_none());
    assert_eq!(fs::read(dir.path().join("fresh.txt")).unwrap(), b"");
    wait_screen(&mut host, "fresh.txt");
    // The cursor lands on what was made.
    pump(&mut host, "the cursor", |host| {
        under_cursor(host).is_some_and(|p| p.ends_with("fresh.txt"))
    });

    key(&mut host, KeyCode::F(7));
    paste(&mut host, "made");
    key(&mut host, KeyCode::Enter);
    assert!(dir.path().join("made").is_dir());
    wait_screen(&mut host, "made");
}

#[test]
fn creating_refuses_a_taken_name_and_a_name_that_leaves_the_folder() {
    let dir = fixture();
    let mut host = open(dir.path());

    key_with(&mut host, KeyCode::Char('n'), KeyModifiers::CONTROL);
    paste(&mut host, "alpha.txt");
    key(&mut host, KeyCode::Enter);
    let shown = modal_text(&mut host);
    assert!(shown.contains("Could not create alpha.txt"), "{shown}");
    key(&mut host, KeyCode::Enter);
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha.txt")).unwrap(),
        "alpha\n"
    );

    key(&mut host, KeyCode::F(7));
    paste(&mut host, "../escaped");
    key(&mut host, KeyCode::Enter);
    assert!(host.modal().is_some(), "an error dialog");
    assert!(!dir.path().parent().unwrap().join("escaped").exists());

    // Esc on the prompt makes nothing.
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::F(7));
    paste(&mut host, "never");
    key(&mut host, KeyCode::Esc);
    assert!(host.modal().is_none());
    assert!(!dir.path().join("never").exists());
}

#[test]
fn rename_gives_the_entry_its_new_name() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(2));
    let shown = modal_text(&mut host);
    assert!(
        shown.contains("alpha.txt"),
        "prefilled with the name:\n{shown}"
    );
    retype(&mut host, "omega.txt");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(!dir.path().join("alpha.txt").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("omega.txt")).unwrap(),
        "alpha\n"
    );
    wait_screen(&mut host, "omega.txt");

    // A folder too, with what is in it.
    select(&mut host, &dir.path().join("docs"));
    key(&mut host, KeyCode::F(2));
    retype(&mut host, "manual");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(dir.path().join("manual/guide.md").is_file());
    assert!(!dir.path().join("docs").exists());
}

#[test]
fn rename_onto_a_taken_name_asks_before_replacing() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(2));
    retype(&mut host, "notes.md");
    key(&mut host, KeyCode::Enter);
    pump(&mut host, "the conflict dialog", |host| {
        matches!(host.modal(), Some(ActiveModal::Conflict(_)))
    });
    // Skip: both files stay as they were.
    key(&mut host, KeyCode::Right);
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert_eq!(
        fs::read_to_string(dir.path().join("alpha.txt")).unwrap(),
        "alpha\n"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "# Notes\n"
    );
}

#[test]
fn delete_asks_first_and_starts_on_no() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));

    key_with(&mut host, KeyCode::F(8), KeyModifiers::SHIFT);
    assert!(
        matches!(host.modal(), Some(ActiveModal::Confirm(_))),
        "a confirmation"
    );
    let shown = screen(&mut host);
    assert!(shown.contains("alpha.txt"), "{shown}");
    // Enter takes the default answer, which is No.
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(dir.path().join("alpha.txt").exists());

    key_with(&mut host, KeyCode::F(8), KeyModifiers::SHIFT);
    key(&mut host, KeyCode::Esc);
    settle(&mut host);
    assert!(dir.path().join("alpha.txt").exists());

    key_with(&mut host, KeyCode::F(8), KeyModifiers::SHIFT);
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host);
    assert!(!dir.path().join("alpha.txt").exists());
    let shown = screen(&mut host);
    assert!(shown.contains("Deleted alpha.txt"), "{shown}");
    assert!(!shown.contains("  alpha.txt"), "still listed:\n{shown}");
}

#[test]
fn delete_takes_a_folder_with_its_contents_and_several_marked_entries() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("docs"));
    key_with(&mut host, KeyCode::F(8), KeyModifiers::SHIFT);
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host);
    assert!(!dir.path().join("docs").exists());

    let marked = host
        .tool_mut()
        .file_manager_mut()
        .apply_selection_mask("*.md", true)
        + host
            .tool_mut()
            .file_manager_mut()
            .apply_selection_mask("*.rs", true);
    assert_eq!(marked, 2);
    key_with(&mut host, KeyCode::F(8), KeyModifiers::SHIFT);
    let shown = modal_text(&mut host);
    assert!(shown.contains('2'), "{shown}");
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host);
    assert!(!dir.path().join("notes.md").exists());
    assert!(!dir.path().join("beta.rs").exists());
    assert!(dir.path().join("alpha.txt").exists());
}

/// The delete key moves to the trash in termide; here too, and it asks.
#[test]
fn the_delete_key_asks_before_moving_to_the_trash() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(8));
    assert!(matches!(host.modal(), Some(ActiveModal::Confirm(_))));
    key(&mut host, KeyCode::Esc);
    settle(&mut host);
    assert!(dir.path().join("alpha.txt").exists());
}

// --------------------------------------------------------------------
// Copy and move
// --------------------------------------------------------------------

fn wait_conflict(host: &mut FilesHost) {
    pump(host, "the conflict dialog", |host| {
        matches!(host.modal(), Some(ActiveModal::Conflict(_)))
    });
}

/// Answer the conflict dialog on screen with "Rename" (the third choice).
fn pick_rename(host: &mut FilesHost) {
    key(host, KeyCode::Home);
    key(host, KeyCode::Right);
    key(host, KeyCode::Right);
    key(host, KeyCode::Enter);
}

/// `src/` with three files and `dst/` holding other versions of two of them.
fn clash() -> TestDir {
    let dir = test_dir();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::create_dir(root.join("dst")).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        fs::write(root.join("src").join(name), format!("new {name}\n")).unwrap();
    }
    for name in ["a.txt", "b.txt"] {
        fs::write(root.join("dst").join(name), format!("old {name}\n")).unwrap();
    }
    dir
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Start copying (`F5`) or moving (`F6`) everything in `src/` to `dst/`.
fn transfer_all(dir: &Path, function_key: u8) -> FilesHost {
    let mut host = open(&dir.join("src"));
    assert_eq!(
        host.tool_mut()
            .file_manager_mut()
            .apply_selection_mask("*", true),
        3
    );
    key(&mut host, KeyCode::F(function_key));
    retype(&mut host, "../dst/");
    key(&mut host, KeyCode::Enter);
    host
}

#[test]
fn copy_asks_where_to_starting_from_the_current_folder() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(5));
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
    let shown = screen(&mut host);
    let here = dunce::canonicalize(dir.path()).unwrap();
    assert!(shown.contains("Copy alpha.txt to:"), "{shown}");
    assert!(
        shown.contains(&format!("{}{}", here.display(), std::path::MAIN_SEPARATOR)),
        "prefilled with the folder:\n{shown}"
    );
    // The field ends in the folder's separator: a name typed goes inside.
    paste(&mut host, "empty/");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert_eq!(read(dir.path().join("empty/alpha.txt")), "alpha\n");
    assert_eq!(read(dir.path().join("alpha.txt")), "alpha\n");
    assert!(screen(&mut host).contains("Copied alpha.txt"));
}

#[test]
fn copy_to_a_new_name_and_into_a_folder_that_is_made() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(5));
    retype(&mut host, "copy.txt");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert_eq!(read(dir.path().join("copy.txt")), "alpha\n");
    wait_screen(&mut host, "copy.txt");

    select(&mut host, &dir.path().join("docs"));
    key(&mut host, KeyCode::F(5));
    retype(&mut host, "new/deep/");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert_eq!(read(dir.path().join("new/deep/docs/guide.md")), "# Guide\n");
    assert!(dir.path().join("docs/guide.md").exists());
}

#[test]
fn copy_escaped_or_into_itself_changes_nothing() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("docs"));
    key(&mut host, KeyCode::F(5));
    key(&mut host, KeyCode::Esc);
    settle(&mut host);
    assert!(host.modal().is_none());

    key(&mut host, KeyCode::F(5));
    retype(&mut host, "docs/inner/");
    key(&mut host, KeyCode::Enter);
    let shown = modal_text(&mut host);
    assert!(shown.contains("inside itself"), "{shown}");
    key(&mut host, KeyCode::Enter);

    key(&mut host, KeyCode::F(5));
    retype(&mut host, "sftp://example.invalid/x/");
    key(&mut host, KeyCode::Enter);
    let shown = modal_text(&mut host);
    assert!(shown.contains(NOT_AVAILABLE), "{shown}");
}

#[test]
fn move_takes_the_entries_away() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(6));
    let shown = modal_text(&mut host);
    assert!(shown.contains("Move alpha.txt to:"), "{shown}");
    paste(&mut host, "empty/");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(!dir.path().join("alpha.txt").exists());
    assert_eq!(read(dir.path().join("empty/alpha.txt")), "alpha\n");

    select(&mut host, &dir.path().join("docs"));
    key(&mut host, KeyCode::F(6));
    paste(&mut host, "empty/");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(!dir.path().join("docs").exists());
    assert_eq!(read(dir.path().join("empty/docs/guide.md")), "# Guide\n");
    pump(&mut host, "the listing", |host| {
        !screen(host).contains("/docs")
    });
}

#[test]
fn a_conflict_can_be_overwritten_or_skipped_one_by_one() {
    let dir = clash();
    let mut host = transfer_all(dir.path(), 5);
    wait_conflict(&mut host);
    let shown = screen(&mut host);
    assert!(
        shown.contains("Overwrite") && shown.contains("Skip"),
        "{shown}"
    );
    assert!(shown.contains("Rename"), "{shown}");
    // Nothing is replaced while the question is open.
    assert_eq!(read(dir.path().join("dst/a.txt")), "old a.txt\n");
    assert!(host.tool().is_busy());

    // First conflict: overwrite. Second: skip.
    key(&mut host, KeyCode::Enter);
    pump(&mut host, "the first answer to land", |_| {
        fs::read_to_string(dir.path().join("dst/a.txt")).is_ok_and(|t| t.starts_with("new"))
            || fs::read_to_string(dir.path().join("dst/b.txt")).is_ok_and(|t| t.starts_with("new"))
    });
    wait_conflict(&mut host);
    key(&mut host, KeyCode::Right);
    key(&mut host, KeyCode::Enter);
    settle(&mut host);

    let a = read(dir.path().join("dst/a.txt"));
    let b = read(dir.path().join("dst/b.txt"));
    let replaced = [&a, &b].iter().filter(|t| t.starts_with("new")).count();
    assert_eq!(replaced, 1, "one overwritten, one kept: {a:?} {b:?}");
    assert_eq!(read(dir.path().join("dst/c.txt")), "new c.txt\n");
    // A copy leaves the sources.
    assert_eq!(fs::read_dir(dir.path().join("src")).unwrap().count(), 3);
    let shown = screen(&mut host);
    assert!(shown.contains("1 skipped"), "{shown}");
}

#[test]
fn a_conflict_answer_can_apply_to_all() {
    // Skip all.
    let dir = clash();
    let mut host = transfer_all(dir.path(), 5);
    wait_conflict(&mut host);
    for _ in 0..4 {
        key(&mut host, KeyCode::Right);
    }
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(host.modal().is_none(), "asked once");
    assert_eq!(read(dir.path().join("dst/a.txt")), "old a.txt\n");
    assert_eq!(read(dir.path().join("dst/b.txt")), "old b.txt\n");
    assert_eq!(read(dir.path().join("dst/c.txt")), "new c.txt\n");

    // Overwrite all, as a move: the sources go.
    let dir = clash();
    let mut host = transfer_all(dir.path(), 6);
    wait_conflict(&mut host);
    for _ in 0..3 {
        key(&mut host, KeyCode::Right);
    }
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert!(host.modal().is_none(), "asked once");
    for name in ["a.txt", "b.txt", "c.txt"] {
        assert_eq!(
            read(dir.path().join("dst").join(name)),
            format!("new {name}\n")
        );
    }
    assert_eq!(fs::read_dir(dir.path().join("src")).unwrap().count(), 0);

    // Rename all: both versions are kept.
    let dir = clash();
    let mut host = transfer_all(dir.path(), 5);
    wait_conflict(&mut host);
    key(&mut host, KeyCode::End);
    key(&mut host, KeyCode::Enter);
    settle(&mut host);
    assert_eq!(read(dir.path().join("dst/a.txt")), "old a.txt\n");
    assert_eq!(read(dir.path().join("dst/b.txt")), "old b.txt\n");
    assert_eq!(fs::read_dir(dir.path().join("dst")).unwrap().count(), 5);
}

#[test]
fn a_conflict_can_be_renamed_and_a_taken_new_name_is_asked_about() {
    let dir = fixture();
    fs::write(dir.path().join("empty/alpha.txt"), "old\n").unwrap();
    fs::write(dir.path().join("empty/taken.txt"), "taken\n").unwrap();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("alpha.txt"));
    key(&mut host, KeyCode::F(5));
    paste(&mut host, "empty/");
    key(&mut host, KeyCode::Enter);
    wait_conflict(&mut host);

    // Rename: the name is asked for, starting from the item's own.
    pick_rename(&mut host);
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
    // Esc goes back to the question rather than dropping the operation.
    key(&mut host, KeyCode::Esc);
    assert!(matches!(host.modal(), Some(ActiveModal::Conflict(_))));
    pick_rename(&mut host);
    // A name that is taken too is asked about, not replaced unasked.
    retype(&mut host, "taken.txt");
    key(&mut host, KeyCode::Enter);
    assert!(matches!(host.modal(), Some(ActiveModal::Conflict(_))));
    assert_eq!(read(dir.path().join("empty/taken.txt")), "taken\n");
    pick_rename(&mut host);
    retype(&mut host, "second.txt");
    key(&mut host, KeyCode::Enter);
    settle(&mut host);

    assert_eq!(read(dir.path().join("empty/second.txt")), "alpha\n");
    assert_eq!(read(dir.path().join("empty/alpha.txt")), "old\n");
    assert_eq!(read(dir.path().join("empty/taken.txt")), "taken\n");
}

#[test]
fn dismissing_a_conflict_cancels_the_rest() {
    let dir = clash();
    let mut host = transfer_all(dir.path(), 6);
    wait_conflict(&mut host);
    key(&mut host, KeyCode::Esc);
    settle(&mut host);
    assert!(host.modal().is_none());
    assert_eq!(read(dir.path().join("dst/a.txt")), "old a.txt\n");
    assert_eq!(read(dir.path().join("dst/b.txt")), "old b.txt\n");
    // Nothing that clashed was moved away.
    assert!(dir.path().join("src/a.txt").exists());
    assert!(dir.path().join("src/b.txt").exists());
    let shown = screen(&mut host);
    assert!(shown.contains("Move cancelled"), "{shown}");
}

// --------------------------------------------------------------------
// Progress, cancel, file watching
// --------------------------------------------------------------------

#[test]
fn a_long_operation_shows_progress_and_keeps_the_interface_alive() {
    let dir = clash();
    let mut host = transfer_all(dir.path(), 5);
    // The worker now waits on a conflict: an operation that takes as long
    // as the test likes.
    wait_conflict(&mut host);
    assert!(host.tool().progress().is_none(), "not at once");
    std::thread::sleep(PROGRESS_AFTER + Duration::from_millis(50));
    let before = Instant::now();
    host.tick();
    assert!(
        before.elapsed() < Duration::from_millis(50),
        "a tick never waits"
    );
    assert!(host.is_dirty(), "the box is drawn without a key press");
    // The conflict dialog sits over the box; look at the layer under it.
    let mut buf = Buffer::empty(AREA);
    let theme = termide_theme::Theme::get_by_name("default");
    host.tool_mut().render_overlay(AREA, &mut buf, theme);
    let shown = text(&buf);
    assert!(shown.contains(" Copy "), "{shown}");
    assert!(shown.contains("3 items"), "{shown}");
    assert!(shown.contains("Esc cancel"), "{shown}");

    key(&mut host, KeyCode::Esc);
    settle(&mut host);
    assert!(host.tool().progress().is_none());
}

#[test]
fn escape_offers_to_cancel_a_running_operation() {
    let dir = test_dir();
    let root = dir.path();
    fs::create_dir(root.join("many")).unwrap();
    const FILES: usize = 6000;
    for i in 0..FILES {
        fs::write(root.join("many").join(format!("f{i:05}")), b"x").unwrap();
    }
    let mut host = open(root);
    select(&mut host, &root.join("many"));
    key(&mut host, KeyCode::F(5));
    retype(&mut host, "copy");
    key(&mut host, KeyCode::Enter);
    assert!(host.tool().is_busy(), "the copy outlives its first poll");

    // While it runs the panel takes no keys: this would start a delete.
    key_with(&mut host, KeyCode::F(8), KeyModifiers::SHIFT);
    assert!(host.modal().is_none());

    key(&mut host, KeyCode::Esc);
    assert!(
        matches!(host.modal(), Some(ActiveModal::Confirm(_))),
        "asked before cancelling"
    );
    let shown = screen(&mut host);
    assert!(shown.contains("stop now?"), "{shown}");
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host);

    let copied = fs::read_dir(root.join("copy")).map_or(0, |d| d.count());
    assert!(
        copied < FILES,
        "stopped part-way, {copied} of {FILES} copied"
    );
    assert_eq!(fs::read_dir(root.join("many")).unwrap().count(), FILES);
    let shown = screen(&mut host);
    assert!(shown.contains("Copy cancelled"), "{shown}");
    // And the panel has its keys back.
    key(&mut host, KeyCode::F(7));
    assert!(matches!(host.modal(), Some(ActiveModal::Input(_))));
}

#[test]
fn answering_no_lets_the_operation_finish() {
    let dir = clash();
    let mut host = transfer_all(dir.path(), 5);
    wait_conflict(&mut host);
    // Overwrite all, then ask to cancel and decline.
    for _ in 0..3 {
        key(&mut host, KeyCode::Right);
    }
    key(&mut host, KeyCode::Enter);
    if host.tool().is_busy() {
        key(&mut host, KeyCode::Esc);
        if host.modal().is_some() {
            key(&mut host, KeyCode::Char('n'));
        }
    }
    settle(&mut host);
    for name in ["a.txt", "b.txt", "c.txt"] {
        assert_eq!(
            read(dir.path().join("dst").join(name)),
            format!("new {name}\n")
        );
    }
}

#[test]
fn changes_made_outside_show_up() {
    let dir = fixture();
    let mut host = open(dir.path());
    // Let the watch settle in, as it would long before a user acts.
    let until = Instant::now() + Duration::from_millis(100);
    pump(&mut host, "the watch", |_| Instant::now() > until);

    fs::write(dir.path().join("outside.txt"), "made elsewhere\n").unwrap();
    wait_screen(&mut host, "outside.txt");
    fs::remove_file(dir.path().join("alpha.txt")).unwrap();
    pump(&mut host, "the removal", |host| {
        !screen(host).contains("alpha.txt")
    });
    fs::create_dir(dir.path().join("grown")).unwrap();
    wait_screen(&mut host, "/grown");
}

#[test]
fn a_file_made_before_the_watch_is_in_place_shows_up() {
    let dir = fixture();
    let plain = test_dir();
    fs::write(plain.path().join("one.txt"), "1\n").unwrap();
    // In a repository the watch goes in over several ticks, elsewhere at once.
    for path in [dir.path(), plain.path()] {
        let mut tool = FilesTool::open(Some(path)).unwrap();
        tool.set_core(None);
        let mut host = Host::new(tool, &HostOptions { theme: None });
        fs::write(path.join("early.txt"), "made at once\n").unwrap();
        wait_screen(&mut host, "early.txt");
    }
}

#[test]
fn a_click_puts_the_cursor_on_the_row_under_the_pointer() {
    let dir = fixture();
    let mut host = open(dir.path());
    let shown = screen(&mut host);
    let row = shown
        .lines()
        .position(|line| line.contains("alpha.txt"))
        .unwrap();
    host.handle_event(Event::Mouse(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: 8,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    }));
    assert!(
        under_cursor(&host).is_some_and(|path| path.ends_with("alpha.txt")),
        "{:?}",
        under_cursor(&host)
    );
}

#[test]
fn the_watch_follows_into_another_folder() {
    let dir = fixture();
    let mut host = open(dir.path());
    select(&mut host, &dir.path().join("docs"));
    key(&mut host, KeyCode::Enter);
    wait_screen(&mut host, "guide.md");
    let until = Instant::now() + Duration::from_millis(100);
    pump(&mut host, "the watch", |_| Instant::now() > until);
    fs::write(dir.path().join("docs/added.md"), "# Added\n").unwrap();
    wait_screen(&mut host, "added.md");
}

#[cfg(unix)]
#[test]
fn file_info_applies_a_permission_switch_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let dir = fixture();
    let file = dir.path().join("alpha.txt");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let mut host = open(dir.path());
    select(&mut host, &file);
    key(&mut host, KeyCode::F(12));
    assert!(matches!(host.modal(), Some(ActiveModal::InfoAction(_))));
    let shown = screen(&mut host);
    assert!(shown.contains("alpha.txt"), "{shown}");
    // Up from the buttons into the switches, and flip one: the mode is on
    // disk while the dialog is still open.
    // (The owner's read and write switches are locked: use the group's.)
    key(&mut host, KeyCode::Up);
    key(&mut host, KeyCode::Down);
    key(&mut host, KeyCode::Char(' '));
    assert!(host.modal().is_some(), "{}", screen(&mut host));
    let mode = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o604, "{}", screen(&mut host));
}
