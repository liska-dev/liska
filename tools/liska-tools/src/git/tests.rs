//! The git status tool against throwaway repositories, driven through the
//! host without a terminal.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use termide_modal::ActiveModal;

use super::*;
use crate::host::{Host, HostOptions};

/// Keep the user's and the system's git configuration out of the tests,
/// for the git the tests run and the git the tool runs alike.
pub(crate) fn isolate_git() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    });
}

/// Run git in `dir`; panics with git's words when it fails.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    isolate_git();
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A repository on `main` with one commit holding `a.txt` and `src/lib.rs`.
pub(crate) fn repo() -> (tempfile::TempDir, PathBuf) {
    isolate_git();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap().join("repo");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.name", "Test"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "fn main() {}\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    (dir, root)
}

pub(crate) const AREA: Rect = Rect {
    x: 0,
    y: 0,
    width: 100,
    height: 30,
};

pub(crate) fn screen<T: Tool>(host: &mut Host<T>) -> String {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    let mut out = String::new();
    for y in 0..AREA.height {
        for x in 0..AREA.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// Tick the host until `done` says the screen is as wanted.
pub(crate) fn settle<T: Tool>(
    host: &mut Host<T>,
    what: &str,
    mut done: impl FnMut(&mut Host<T>, &str) -> bool,
) -> String {
    let start = Instant::now();
    loop {
        host.tick();
        let text = screen(host);
        if done(host, &text) {
            return text;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "timed out waiting for {what}:\n{text}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Tick until the first lists show `shows` and the focus has moved to them from
/// the repository's button. On a slow machine the lists are drawn before that.
pub(crate) fn settle_first(host: &mut Host<GitTool>, shows: &str) {
    settle(host, shows, |host, text| {
        text.contains(shows) && !host.tool().focus_files
    });
}

/// The text drawn on a background other than the pane's: the cursor row
/// or the focused button.
pub(crate) fn marked<T: Tool>(host: &mut Host<T>) -> Vec<String> {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    let plain = buf[(AREA.width - 2, AREA.height - 2)].bg;
    let mut out = Vec::new();
    for y in 1..AREA.height - 1 {
        let mut run = String::new();
        for x in 1..AREA.width - 1 {
            let cell = &buf[(x, y)];
            if cell.bg != plain {
                run.push_str(cell.symbol());
            } else if !run.is_empty() {
                out.push(std::mem::take(&mut run).trim().to_string());
            }
        }
        if !run.is_empty() {
            out.push(run.trim().to_string());
        }
    }
    out
}

pub(crate) fn key<T: Tool>(host: &mut Host<T>, code: KeyCode) {
    host.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn key_with(host: &mut Host<GitTool>, code: KeyCode, modifiers: KeyModifiers) {
    host.handle_event(Event::Key(KeyEvent::new(code, modifiers)));
}

fn open(path: &Path) -> Host<GitTool> {
    isolate_git();
    let tool = GitTool::open(path).unwrap();
    Host::new(tool, &HostOptions { theme: None })
}

/// A host whose first status has landed and whose focus is in the files
/// (or on the buttons when nothing has changed), with every "open" request
/// recorded instead of carried out.
fn ready(path: &Path, shows: &str) -> (Host<GitTool>, Rc<RefCell<Vec<OpenRequest>>>) {
    let mut host = open(path);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&opened);
    host.tool_mut().set_opener(move |request| {
        record.borrow_mut().push(request.clone());
        Ok(Opened::InCore)
    });
    settle_first(&mut host, shows);
    (host, opened)
}

/// Move the cursor down to the row or button whose text ends with `name`.
fn select(host: &mut Host<GitTool>, name: &str) {
    for _ in 0..60 {
        // A row ends with its letter, or the buttons of the cursor's row.
        if marked(host)
            .iter()
            .any(|m| m.ends_with(name) || m.split_whitespace().any(|w| w.ends_with(name)))
        {
            return;
        }
        key(host, KeyCode::Down);
    }
    panic!("no row {name}:\n{}", screen(host));
}

/// Open the `… More` menu and choose the item that starts with `label`.
fn menu(host: &mut Host<GitTool>, label: &str) {
    key(host, KeyCode::Char('m'));
    for _ in 0..24 {
        if marked(host).iter().any(|m| m.starts_with(label)) {
            key(host, KeyCode::Enter);
            return;
        }
        key(host, KeyCode::Down);
    }
    panic!("no menu item {label}:\n{}", screen(host));
}

fn type_text(host: &mut Host<GitTool>, text: &str) {
    for ch in text.chars() {
        key(host, KeyCode::Char(ch));
    }
}

fn staged(root: &Path) -> String {
    git(root, &["diff", "--cached", "--name-only"])
}

#[test]
fn a_folder_outside_any_repository_says_so_and_any_key_closes() {
    isolate_git();
    let dir = tempfile::tempdir().unwrap();
    let mut host = open(dir.path());
    assert!(!host.tool().has_repo());
    let text = screen(&mut host);
    assert!(text.contains("is not in a git repository"), "{text}");
    assert!(text.contains("[Initialize repository]"), "{text}");
    assert!(text.contains("any other key closes"), "{text}");
    host.tick();
    assert!(!host.should_quit());
    key(&mut host, KeyCode::Char('x'));
    assert!(host.should_quit());
}

#[test]
fn i_makes_a_folder_a_repository_and_shows_it() {
    isolate_git();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join("notes.txt"), "x\n").unwrap();
    let mut host = open(&root);
    key(&mut host, KeyCode::Char('i'));
    assert!(root.join(".git").is_dir());
    assert!(host.tool().has_repo());
    settle(&mut host, "the new file", |_, text| {
        text.contains("notes.txt")
    });
    assert!(!host.should_quit());
}

#[test]
fn a_click_on_the_button_makes_the_repository() {
    use crossterm::event::MouseButton;
    isolate_git();
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let mut host = open(&root);
    click_on(&mut host, "[Initialize repository]", 0, MouseButton::Left);
    settle(&mut host, "the repository", |host, _| {
        host.tool().has_repo()
    });
    assert!(root.join(".git").is_dir());
}

#[test]
fn a_path_that_does_not_exist_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(GitTool::open(&dir.path().join("missing")).is_err());
}

#[test]
fn a_clean_repository_shows_empty_sections() {
    let (_dir, root) = repo();
    let (mut host, _) = ready(&root, "repo (main) *0");
    let text = screen(&mut host);
    assert!(text.contains("─ Changes (0)"), "{text}");
    assert!(!text.contains("Staged Changes"), "{text}");
    // An empty list has no buttons; the bar is there all the same.
    assert!(
        !text.contains("[+]") && text.contains("[c Commit]"),
        "{text}"
    );
    assert!(
        text.contains("[s Stage]") && text.contains("? help"),
        "the bar: {text}"
    );
}

#[test]
fn changes_show_as_a_tree() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/new.rs"), "x\n").unwrap();
    let (mut host, _) = ready(&root, "new.rs");
    let text = screen(&mut host);
    assert!(text.contains("repo (main) *2"), "{text}");
    assert!(text.contains("─ Changes (2)"), "{text}");
    assert!(text.contains(" a.txt"), "{text}");
    assert!(text.contains("/src"), "{text}");
    assert!(text.contains("└─ new.rs"), "{text}");
    assert!(text.contains("[+] [×]"), "the list's buttons:\n{text}");
}

#[test]
fn a_wholly_new_folder_is_one_folded_line_that_opens() {
    let (_dir, root) = repo();
    std::fs::create_dir_all(root.join(".claude/skills")).unwrap();
    std::fs::write(root.join(".claude/skills/a.md"), "").unwrap();
    std::fs::write(root.join(".claude/b.md"), "").unwrap();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "/.claude");
    let text = screen(&mut host);
    let folded = text
        .lines()
        .find(|line| line.contains("/.claude"))
        .expect("the folder's line");
    assert!(
        folded.contains("· 2 files") && folded.trim_end_matches('│').trim_end().ends_with('U'),
        "{text}"
    );
    assert!(!text.contains("a.md"), "its files stay folded:\n{text}");
    select(&mut host, "/.claude");
    key(&mut host, KeyCode::Enter);
    let text = screen(&mut host);
    assert!(text.contains("a.md") && text.contains("b.md"), "{text}");
}

#[test]
fn a_conflict_has_its_own_list_marked_with_an_exclamation_mark() {
    let (_dir, root) = repo();
    git(&root, &["checkout", "-q", "-b", "other"]);
    std::fs::write(root.join("a.txt"), "other\n").unwrap();
    git(&root, &["commit", "-q", "-am", "other"]);
    git(&root, &["checkout", "-q", "main"]);
    std::fs::write(root.join("a.txt"), "main\n").unwrap();
    git(&root, &["commit", "-q", "-am", "main"]);
    let merged = std::process::Command::new("git")
        .args(["merge", "-q", "other"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(!merged.status.success(), "the merge stops on the conflict");
    let (mut host, _) = ready(&root, "Merge Changes (1)");
    let text = screen(&mut host);
    let row = text.lines().find(|l| l.contains(" a.txt")).expect("a.txt");
    assert!(
        row.trim_end_matches('│').trim_end().ends_with('!'),
        "{text}"
    );
    assert!(!text.contains("─ Changes (1)"), "listed once:\n{text}");
}

#[test]
fn t_switches_to_a_flat_list_and_back() {
    let (_dir, root) = repo();
    std::fs::create_dir_all(root.join("src/deep")).unwrap();
    std::fs::write(root.join("src/deep/new.rs"), "").unwrap();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "src"]);
    let (mut host, _) = ready(&root, "new.rs");
    assert!(screen(&mut host).contains("/deep"), "a tree first");
    key(&mut host, KeyCode::Char('t'));
    let text = screen(&mut host);
    let row = text.lines().find(|l| l.contains("new.rs")).expect("new.rs");
    assert!(
        row.contains("new.rs  src/deep/") && !text.contains("/deep "),
        "{text}"
    );
    key(&mut host, KeyCode::Char('t'));
    assert!(screen(&mut host).contains("/deep"), "the tree again");
}

#[test]
fn the_settings_put_new_files_in_their_own_list_or_hide_them() {
    let (dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("new.txt"), "new\n").unwrap();
    let (mut host, _) = ready(&root, "new.txt");
    let config = dir.path().join("config.toml");
    std::fs::write(&config, "[git]\nuntracked = \"separate\"\n").unwrap();
    host.tool_mut().follow_settings_at(config.clone());
    let text = screen(&mut host);
    assert!(
        text.contains("─ Changes (1)") && text.contains("Untracked Changes (1)"),
        "{text}"
    );
    std::fs::write(&config, "[git]\nuntracked = \"hidden\"\n").unwrap();
    host.tool_mut().follow_settings_at(config);
    let text = screen(&mut host);
    assert!(
        !text.contains("new.txt") && text.contains("a.txt"),
        "{text}"
    );
}

#[test]
fn the_untracked_setting_is_read_from_the_git_section() {
    use super::untracked_mode;
    use liska_git_pane::UntrackedMode;
    assert_eq!(untracked_mode(""), UntrackedMode::Mixed);
    assert_eq!(
        untracked_mode("[git]\nuntracked = \"separate\""),
        UntrackedMode::Separate
    );
    assert_eq!(
        untracked_mode("[git]\nuntracked = \"hidden\""),
        UntrackedMode::Hidden
    );
    assert_eq!(untracked_mode("not toml ["), UntrackedMode::Mixed);
    assert_eq!(
        untracked_mode("[ui]\nuntracked = \"hidden\""),
        UntrackedMode::Mixed
    );
}

#[test]
fn staged_and_unstaged_changes_show_in_their_sections() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    git(&root, &["add", "b.txt"]);
    let (mut host, _) = ready(&root, "b.txt");
    let text = screen(&mut host);
    let unstaged = text.find("─ Changes (1)").expect("unstaged header");
    let staged = text.find("Staged Changes (1)").expect("staged header");
    let a = text.find(" a.txt").expect("a.txt");
    let b = text.find(" b.txt").expect("b.txt");
    // Staged changes come first, as in VS Code.
    assert!(staged < b && b < unstaged && unstaged < a, "{text}");
    assert!(
        text.contains("[−]") && text.contains("[c Commit]"),
        "{text}"
    );
}

#[test]
fn started_in_a_subfolder_or_on_a_file_the_repository_is_found() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "changed\n").unwrap();
    for start in [root.join("src"), root.join("src/lib.rs")] {
        let (mut host, _) = ready(&start, "a.txt");
        assert!(screen(&mut host).contains("repo (main) *1"));
    }
}

#[test]
fn started_in_a_linked_worktree_that_worktree_is_shown() {
    let (dir, root) = repo();
    let tree = dunce::canonicalize(dir.path()).unwrap().join("wt");
    git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            tree.to_str().unwrap(),
        ],
    );
    std::fs::write(tree.join("only-here.txt"), "x\n").unwrap();
    std::fs::write(root.join("main-copy.txt"), "x\n").unwrap();
    let (mut host, opened) = ready(&tree, "only-here.txt");
    let text = screen(&mut host);
    assert!(text.contains("(side)"), "{text}");
    assert!(!text.contains("main-copy.txt"), "{text}");
    // And the panel acts in it.
    select(&mut host, "only-here.txt");
    key(&mut host, KeyCode::Enter);
    assert_eq!(opened.borrow()[0].path, tree.join("only-here.txt"));
    key(&mut host, KeyCode::Char('s'));
    settle(&mut host, "the file staged", |_, _| {
        staged(&tree).contains("only-here.txt")
    });
}

#[test]
fn started_in_a_submodule_that_submodule_is_shown() {
    let (dir, root) = repo();
    let (_other_dir, other) = repo();
    git(
        &root,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            other.to_str().unwrap(),
            "sub",
        ],
    );
    git(&root, &["commit", "-q", "-m", "submodule"]);
    let sub = root.join("sub");
    std::fs::write(sub.join("in-sub.txt"), "x\n").unwrap();
    std::fs::write(root.join("in-outer.txt"), "x\n").unwrap();
    let (mut host, _) = ready(&sub, "in-sub.txt");
    let text = screen(&mut host);
    assert!(text.contains("sub (main)"), "{text}");
    assert!(!text.contains("in-outer.txt"), "{text}");
    drop(dir);
}

#[test]
fn stage_and_unstage_keys_move_a_file_between_the_sections() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('s'));
    let text = settle(&mut host, "a.txt staged", |_, text| {
        text.contains("Staged Changes (1)") && text.contains("─ Changes (0)")
    });
    assert!(staged(&root).contains("a.txt"), "{text}");

    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('u'));
    settle(&mut host, "a.txt unstaged", |_, text| {
        !text.contains("Staged Changes") && text.contains("─ Changes (1)")
    });
    assert_eq!(staged(&root), "");
    // The change itself is untouched.
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\nTWO\n"
    );
}

#[test]
fn stage_all_and_unstage_all_buttons() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/new.rs"), "x\n").unwrap();
    let (mut host, _) = ready(&root, "new.rs");
    menu(&mut host, "Stage all");
    settle(&mut host, "all staged", |_, text| {
        text.contains("Staged Changes (2)")
    });
    assert_eq!(staged(&root), "a.txt\nsrc/new.rs\n");
    menu(&mut host, "Unstage all");
    settle(&mut host, "all unstaged", |_, text| {
        !text.contains("Staged Changes")
    });
    assert_eq!(staged(&root), "");
}

#[test]
fn discard_asks_first_and_restores_the_file() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    select(&mut host, "a.txt");

    // Declined: nothing happens.
    key(&mut host, KeyCode::Backspace);
    let text = screen(&mut host);
    assert!(host.modal().is_some(), "{text}");
    assert!(text.contains("a.txt"), "{text}");
    key(&mut host, KeyCode::Esc);
    assert!(host.modal().is_none());
    assert!(!host.tool().is_busy());
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\nTWO\n"
    );

    // Confirmed: the committed content is back and the row is gone.
    key(&mut host, KeyCode::Backspace);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "a.txt restored", |host, text| {
        !host.tool().is_busy() && text.contains("─ Changes (0)")
    });
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
}

#[test]
fn discard_of_a_staged_file_unstages_and_restores_it() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Delete);
    key(&mut host, KeyCode::Enter);
    // The lists alone do not say that it is done: they are read one after the
    // other, while git is still putting the file back.
    settle(&mut host, "a.txt restored", |host, text| {
        !host.tool().is_busy() && !text.contains("Staged Changes") && text.contains("─ Changes (0)")
    });
    assert_eq!(staged(&root), "");
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
}

#[test]
fn deleting_a_new_file_asks_plainly_first() {
    let (_dir, root) = repo();
    std::fs::write(root.join("new.txt"), "keep me\n").unwrap();
    let (mut host, _) = ready(&root, "new.txt");
    select(&mut host, "new.txt");
    key(&mut host, KeyCode::Backspace);
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(
        text.contains("Delete 1 new file?") && text.contains("lost for good"),
        "{text}"
    );
    key(&mut host, KeyCode::Esc);
    assert!(root.join("new.txt").exists(), "no is no");

    key(&mut host, KeyCode::Backspace);
    settle(&mut host, "the question", |host, _| host.modal().is_some());
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host, "the file to go", |host, _| {
        !host.tool().is_busy() && !root.join("new.txt").exists()
    });
}

#[test]
fn revert_all_asks_first_and_empties_both_sections() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    git(&root, &["add", "src/lib.rs"]);
    let (mut host, _) = ready(&root, "lib.rs");
    menu(&mut host, "Discard all");
    assert!(host.modal().is_some());
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "everything reverted", |_, text| {
        text.contains("repo (main) *0")
    });
    assert_eq!(git(&root, &["status", "--porcelain"]), "");
}

#[test]
fn space_selects_several_files_and_s_stages_only_them() {
    let (_dir, root) = repo();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(name), format!("{name}\n")).unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "three"]);
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(name), "changed\n").unwrap();
    }
    let (mut host, _) = ready(&root, "c.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char(' '));
    key(&mut host, KeyCode::Char(' '));
    let text = screen(&mut host);
    assert!(
        text.contains("+ a.txt") && text.contains("+ b.txt"),
        "{text}"
    );
    assert!(!text.contains("+ c.txt"), "{text}");
    key(&mut host, KeyCode::Char('s'));
    settle(&mut host, "two staged", |_, text| {
        text.contains("Staged Changes (2)")
    });
    assert_eq!(staged(&root), "a.txt\nb.txt\n");
    assert!(
        !screen(&mut host).contains("+ "),
        "the marks go with the files"
    );
}

#[test]
fn ctrl_a_selects_every_file_and_esc_none() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "lib.rs");
    select(&mut host, "a.txt");
    key_with(&mut host, KeyCode::Char('a'), KeyModifiers::CONTROL);
    let text = screen(&mut host);
    assert!(
        text.contains("+ a.txt") && text.contains("lib.rs"),
        "{text}"
    );
    assert_eq!(
        text.matches("+ ").count(),
        3,
        "two files and their folder:\n{text}"
    );
    key(&mut host, KeyCode::Esc);
    assert!(!screen(&mut host).contains("+ "), "esc clears");
    assert!(!host.should_quit());
}

#[test]
fn shift_down_selects_while_moving() {
    let (_dir, root) = repo();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(name), format!("{name}\n")).unwrap();
    }
    let (mut host, _) = ready(&root, "c.txt");
    select(&mut host, "a.txt");
    key_with(&mut host, KeyCode::Down, KeyModifiers::SHIFT);
    let text = screen(&mut host);
    assert!(
        text.contains("+ a.txt") && text.contains("+ b.txt") && !text.contains("+ c.txt"),
        "{text}"
    );
}

#[test]
fn a_selection_across_lists_stages_what_can_be_staged() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    git(&root, &["add", "b.txt"]);
    let (mut host, _) = ready(&root, "b.txt");
    key_with(&mut host, KeyCode::Char('a'), KeyModifiers::CONTROL);
    key(&mut host, KeyCode::Char('s'));
    settle(&mut host, "a.txt staged", |_, text| {
        text.contains("Staged Changes (2)")
    });
    assert_eq!(staged(&root), "a.txt\nb.txt\n", "b.txt stays staged");
}

#[test]
fn discard_all_keeps_new_files_unless_asked_to_delete_them() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("new.txt"), "keep\n").unwrap();
    let (mut host, _) = ready(&root, "new.txt");
    menu(&mut host, "Discard all");
    let text = settle(&mut host, "the choice", |host, _| host.modal().is_some());
    assert!(
        text.contains("Discard 1 changes") && text.contains("Also delete 1 new file"),
        "{text}"
    );
    // From Cancel, one to the left: "Also delete", two: "Discard".
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "a.txt restored", |host, _| {
        !host.tool().is_busy() && git(&root, &["status", "--porcelain"]) == "?? new.txt\n"
    });

    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    settle(&mut host, "a.txt changed", |_, text| {
        text.contains("─ Changes (2)")
    });
    menu(&mut host, "Discard all");
    settle(&mut host, "the choice", |host, _| host.modal().is_some());
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "everything gone", |host, _| {
        !host.tool().is_busy() && git(&root, &["status", "--porcelain"]).is_empty()
    });
    assert!(!root.join("new.txt").exists());
}

#[test]
fn i_adds_new_files_and_whole_new_folders_to_gitignore() {
    let (_dir, root) = repo();
    std::fs::create_dir_all(root.join(".claude/skills")).unwrap();
    std::fs::write(root.join(".claude/skills/a.md"), "").unwrap();
    std::fs::write(root.join("notes.txt"), "").unwrap();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "notes.txt");
    select(&mut host, "/.claude");
    key(&mut host, KeyCode::Char(' '));
    select(&mut host, "notes.txt");
    key(&mut host, KeyCode::Char(' '));
    key(&mut host, KeyCode::Char('i'));
    let shown = screen(&mut host);
    assert_eq!(
        std::fs::read_to_string(root.join(".gitignore"))
            .unwrap_or_else(|e| panic!("{e}:\n{shown}")),
        "/.claude/\n/notes.txt\n"
    );
    let text = settle(&mut host, "the new files gone from the list", |_, text| {
        !text.contains("notes.txt") && !text.contains("/.claude")
    });
    assert!(text.contains(".gitignore"), "{text}");
}

/// Where `text` is drawn: the column of its first character and its row,
/// the `nth` place from the top.
fn place(host: &mut Host<GitTool>, text: &str, nth: usize) -> (u16, u16) {
    let mut buf = Buffer::empty(AREA);
    host.render(AREA, &mut buf);
    let pattern: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    for y in 0..AREA.height {
        let line: Vec<char> = (0..AREA.width)
            .flat_map(|x| buf[(x, y)].symbol().chars().collect::<Vec<_>>())
            .collect();
        for x in 0..line.len().saturating_sub(pattern.len() - 1) {
            if line[x..x + pattern.len()] == pattern[..] {
                found.push((x as u16, y));
            }
        }
    }
    *found
        .get(nth)
        .unwrap_or_else(|| panic!("no {text} at {nth}:\n{}", screen(host)))
}

/// Click the `nth` place where `text` is drawn.
fn click_on(
    host: &mut Host<GitTool>,
    text: &str,
    nth: usize,
    button: crossterm::event::MouseButton,
) {
    let at = place(host, text, nth);
    click(host, at, button);
}

fn click(
    host: &mut Host<GitTool>,
    (column, row): (u16, u16),
    button: crossterm::event::MouseButton,
) {
    use crossterm::event::{MouseEvent, MouseEventKind};
    for kind in [MouseEventKind::Down(button), MouseEventKind::Up(button)] {
        host.handle_event(Event::Mouse(MouseEvent {
            kind,
            column: column + 1,
            row,
            modifiers: KeyModifiers::NONE,
        }));
    }
}

#[test]
fn the_bar_follows_the_selection_and_a_click_on_it_acts() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    std::fs::write(root.join("new.txt"), "new\n").unwrap();
    let (mut host, _) = ready(&root, "new.txt");
    let text = screen(&mut host);
    assert!(
        text.contains("[s Stage] [u Unstage] [d Discard] [c Commit] [m More]"),
        "{text}"
    );
    key_with(&mut host, KeyCode::Char('a'), KeyModifiers::CONTROL);
    let text = screen(&mut host);
    assert!(
        text.contains("[s Stage 3] [d Discard 3] [i Ignore 1] [esc Clear]")
            && text.contains("3 selected"),
        "{text}"
    );
    assert!(!text.contains("[u Unstage"), "nothing to unstage:\n{text}");
    click_on(&mut host, "[s Stage 3]", 0, MouseButton::Left);
    settle(&mut host, "all staged", |_, text| {
        text.contains("Staged Changes (3)")
    });
}

#[test]
fn a_lists_header_buttons_stage_and_unstage_all_of_it() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "lib.rs");
    click_on(&mut host, "[+] [×] ─", 0, MouseButton::Left);
    settle(&mut host, "both staged", |_, text| {
        text.contains("Staged Changes (2)")
    });
    click_on(&mut host, "[−] ─", 0, MouseButton::Left);
    settle(&mut host, "both unstaged", |_, text| {
        !text.contains("Staged Changes") && text.contains("─ Changes (2)")
    });
}

#[test]
fn the_cursors_row_has_buttons_of_its_own() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    let (mut host, opened) = ready(&root, "b.txt");
    select(&mut host, "b.txt");
    click_on(&mut host, "[+] [×] [¶]", 0, MouseButton::Left);
    settle(&mut host, "b.txt staged", |_, text| {
        text.contains("Staged Changes (1)")
    });
    assert_eq!(staged(&root), "b.txt\n");
    select(&mut host, "a.txt");
    click_on(&mut host, "[¶]", 0, MouseButton::Left);
    assert_eq!(
        *opened.borrow(),
        [OpenRequest::new(root.join("a.txt"), OpenKind::Edit)]
    );
}

#[test]
fn m_opens_more_and_esc_closes_it() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "lib.rs");
    key(&mut host, KeyCode::Char('m'));
    let text = screen(&mut host);
    for item in [
        "Stage all (2)",
        "Discard all…",
        "Select all",
        "Show as list",
        "Refresh",
    ] {
        assert!(text.contains(item), "{item}:\n{text}");
    }
    key(&mut host, KeyCode::Esc);
    assert!(!screen(&mut host).contains("Show as list"), "closed");
    assert!(!host.should_quit());
    menu(&mut host, "Show as list");
    assert!(screen(&mut host).contains("lib.rs  src/"), "a flat list");
}

#[test]
fn a_right_click_opens_the_menu_of_its_files() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    let (mut host, _) = ready(&root, "b.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char(' '));
    // A row outside the selection becomes the selection.
    click_on(&mut host, "b.txt", 0, MouseButton::Right);
    let text = screen(&mut host);
    for item in [
        "Stage 1 file",
        "Discard 1 file",
        "Open file",
        "Open changes",
        "Copy path",
    ] {
        assert!(text.contains(item), "{item}:\n{text}");
    }
    assert!(
        !text.contains("+ a.txt"),
        "a.txt is no longer selected:\n{text}"
    );
    click_on(&mut host, "Stage 1 file", 0, MouseButton::Left);
    settle(&mut host, "b.txt staged", |_, text| {
        text.contains("Staged Changes (1)")
    });
    assert_eq!(staged(&root), "b.txt\n");
}

fn head_count(root: &Path) -> usize {
    git(root, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn esc_leaves_the_message_and_keeps_it() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "draft words");
    key(&mut host, KeyCode::Esc);
    let text = screen(&mut host);
    assert!(
        text.contains("│ draft words") && text.contains("[s Stage]"),
        "{text}"
    );
    assert!(!host.should_quit());
    key(&mut host, KeyCode::Char('c'));
    key(&mut host, KeyCode::End);
    type_text(&mut host, " more");
    assert!(screen(&mut host).contains("│ draft words more"));
}

#[test]
fn ctrl_enter_commits_and_up_brings_messages_back() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "first words");
    key_with(&mut host, KeyCode::Enter, KeyModifiers::CONTROL);
    settle(&mut host, "the commit", |host, _| {
        !host.tool().is_busy() && git(&root, &["log", "-1", "--format=%s"]).trim() == "first words"
    });
    // ↑ in the empty box: the last message, then the one before.
    key(&mut host, KeyCode::Up);
    assert!(screen(&mut host).contains("│ first words"));
    key(&mut host, KeyCode::Up);
    let older = git(&root, &["log", "-1", "--skip=1", "--format=%s"]);
    assert!(screen(&mut host).contains(&format!("│ {}", older.trim())));
    key(&mut host, KeyCode::Down);
    key(&mut host, KeyCode::Down);
    assert!(!screen(&mut host).contains("first words"), "empty again");
}

#[test]
fn with_nothing_staged_commit_asks_to_stage_all_changes() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "lib.rs");
    let before = head_count(&root);
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "both");
    key_with(&mut host, KeyCode::Enter, KeyModifiers::CONTROL);
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(
        text.contains("Nothing is staged") && text.contains("Stage all 2 changes and commit?"),
        "{text}"
    );
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host, "the commit", |host, _| {
        !host.tool().is_busy() && head_count(&root) == before + 1
    });
    assert_eq!(
        git(&root, &["show", "--name-only", "--format=", "HEAD"]),
        "a.txt\nsrc/lib.rs\n"
    );
}

#[test]
fn with_nothing_staged_a_selection_is_what_commit_stages() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "lib.rs");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char(' '));
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "one file");
    key_with(&mut host, KeyCode::Enter, KeyModifiers::CONTROL);
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(
        text.contains("Stage the 1 file selected and commit?")
            || text.contains("Stage the 1 file selected"),
        "{text}"
    );
    key(&mut host, KeyCode::Char('y'));
    settle(&mut host, "the commit", |host, _| {
        !host.tool().is_busy() && git(&root, &["log", "-1", "--format=%s"]).trim() == "one file"
    });
    assert_eq!(
        git(&root, &["show", "--name-only", "--format=", "HEAD"]),
        "a.txt\n"
    );
}

#[test]
fn an_empty_message_commits_nothing() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    let before = head_count(&root);
    key(&mut host, KeyCode::Char('c'));
    key_with(&mut host, KeyCode::Enter, KeyModifiers::CONTROL);
    settle(&mut host, "the hint", |_, text| {
        text.contains("Write a message first")
    });
    assert_eq!(head_count(&root), before);
}

#[test]
fn a_click_on_the_box_starts_writing() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    click_on(&mut host, "c to write a message", 0, MouseButton::Left);
    let text = screen(&mut host);
    assert!(
        text.contains("[ctrl+enter Commit]") && text.contains("↑ last message"),
        "{text}"
    );
}

#[test]
fn the_arrow_menu_amends_the_last_commit() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["commit", "-q", "-am", "the words"]);
    std::fs::write(root.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    let before = head_count(&root);
    click_on(&mut host, "▾]", 0, MouseButton::Left);
    click_on(&mut host, "Amend last commit", 0, MouseButton::Left);
    settle(&mut host, "the amend", |host, text| {
        !host.tool().is_busy() && !text.contains("Staged Changes")
    });
    assert_eq!(head_count(&root), before, "the same number of commits");
    assert_eq!(
        git(&root, &["log", "-1", "--format=%s"]).trim(),
        "the words",
        "its message kept"
    );
    assert_eq!(git(&root, &["show", "HEAD:a.txt"]), "one\nTWO\nthree\n");
}

#[test]
fn amending_a_pushed_commit_asks_first() {
    use crossterm::event::MouseButton;
    let (dir, root) = repo();
    let remote = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "-q", "--bare", &remote.to_string_lossy()],
    );
    git(
        &root,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    git(&root, &["push", "-q", "-u", "origin", "main"]);
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    let head = git(&root, &["rev-parse", "HEAD"]);
    click_on(&mut host, "▾]", 0, MouseButton::Left);
    click_on(&mut host, "Amend last commit", 0, MouseButton::Left);
    let text = settle(&mut host, "the warning", |host, _| host.modal().is_some());
    assert!(
        text.contains("This commit is on origin/main already"),
        "{text}"
    );
    key(&mut host, KeyCode::Esc);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), head, "nothing amended");
}

/// Characters the git pane may draw besides ASCII: the frames' and tree's
/// lines, and symbols Windows' Consolas has as well as the usual Linux and
/// macOS fonts. `▶` is drawn off Windows only; there `►` stands for it.
const SAFE_SYMBOLS: &str = "─│╭╮╰╯├└┌┐┘┬┴┼▶►▼▾▲±≡¶↔−√×…·↑↓█░▒";

fn unsafe_symbols(text: &str) -> Vec<char> {
    let mut found: Vec<char> = text
        .chars()
        .filter(|c| !c.is_ascii() && !SAFE_SYMBOLS.contains(*c))
        .collect();
    found.sort();
    found.dedup();
    found
}

#[test]
fn the_pane_draws_only_symbols_every_font_has() {
    use crossterm::event::MouseButton;
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::create_dir_all(root.join(".claude/skills")).unwrap();
    std::fs::write(root.join(".claude/skills/a.md"), "").unwrap();
    std::fs::write(root.join("src/lib.rs"), "changed\n").unwrap();
    git(&root, &["add", "src/lib.rs"]);
    let (mut host, _) = ready(&root, "/.claude");
    let mut screens = vec![screen(&mut host)];
    select(&mut host, "a.txt");
    screens.push(screen(&mut host));
    key_with(&mut host, KeyCode::Char('a'), KeyModifiers::CONTROL);
    screens.push(screen(&mut host));
    click_on(&mut host, "a.txt", 0, MouseButton::Right);
    screens.push(screen(&mut host));
    key(&mut host, KeyCode::Esc);
    key(&mut host, KeyCode::Esc);
    key(&mut host, KeyCode::Char('m'));
    screens.push(screen(&mut host));
    key(&mut host, KeyCode::Esc);
    click_on(&mut host, "▾]", 0, MouseButton::Left);
    screens.push(screen(&mut host));
    key(&mut host, KeyCode::Esc);
    key(&mut host, KeyCode::Char('c'));
    screens.push(screen(&mut host));
    for text in &screens {
        assert_eq!(unsafe_symbols(text), Vec::<char>::new(), "{text}");
    }
}

#[test]
fn d_discards_as_backspace_does() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('d'));
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(text.contains("Discard the changes to a.txt?"), "{text}");
}

#[test]
fn commit_takes_a_message_and_commits_what_is_staged() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "not staged\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    // `c` goes into the message box at the top; the bar says how to commit.
    key(&mut host, KeyCode::Char('c'));
    let text = screen(&mut host);
    assert!(
        text.contains("[ctrl+enter Commit]") && host.modal().is_none(),
        "{text}"
    );

    // Two lines; `q` is text here, not quit.
    type_text(&mut host, "quick fix");
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::Enter);
    type_text(&mut host, "body");
    assert!(!host.should_quit());
    assert!(screen(&mut host).contains("│ quick fix"));
    // Tab to the Commit button, Enter.
    key(&mut host, KeyCode::Tab);
    key(&mut host, KeyCode::Enter);
    let text = settle(&mut host, "the commit", |host, text| {
        !host.tool().is_busy() && !text.contains("Staged Changes")
    });
    assert!(
        !text.contains("quick fix"),
        "the box is empty again:\n{text}"
    );
    assert_eq!(
        git(&root, &["log", "-1", "--format=%B"]).trim(),
        "quick fix\n\nbody"
    );
    assert_eq!(
        git(&root, &["show", "--name-only", "--format=", "HEAD"]),
        "a.txt\n"
    );
    // The file that was not staged is still a change.
    assert!(text.contains("lib.rs"), "{text}");
    assert!(text.contains("─ Changes (1)"), "{text}");
}

#[test]
fn a_cancelled_or_empty_commit_commits_nothing() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "never");
    key(&mut host, KeyCode::Esc);
    assert!(host.modal().is_none());
    assert!(!host.tool().is_busy());
    assert_eq!(git(&root, &["rev-list", "--count", "HEAD"]).trim(), "1");
    assert!(staged(&root).contains("a.txt"));
}

#[test]
fn a_failed_commit_shows_gits_words() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    git(&root, &["add", "a.txt"]);
    git(&root, &["config", "user.useConfigOnly", "true"]);
    git(&root, &["config", "--unset", "user.email"]);
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "x");
    key(&mut host, KeyCode::Tab);
    key(&mut host, KeyCode::Enter);
    let text = settle(&mut host, "the error", |host, _| host.modal().is_some());
    assert!(text.contains("Commit failed"), "{text}");
    assert_eq!(git(&root, &["rev-list", "--count", "HEAD"]).trim(), "1");
}

#[test]
fn enter_asks_for_the_diff_and_e_for_the_editor() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("b.txt"), "x\n").unwrap();
    git(&root, &["add", "b.txt"]);
    let (mut host, opened) = ready(&root, "b.txt");

    // The staged file is above the changed one.
    select(&mut host, "b.txt");
    key(&mut host, KeyCode::Enter);
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::Char('e'));
    key(&mut host, KeyCode::F(4));
    key(&mut host, KeyCode::F(3));

    let a = root.join("a.txt");
    let b = root.join("b.txt");
    assert_eq!(
        *opened.borrow(),
        [
            OpenRequest::new(&b, OpenKind::Diff { staged: true }),
            OpenRequest::new(&a, OpenKind::Diff { staged: false }),
            OpenRequest::new(&a, OpenKind::Edit),
            OpenRequest::new(&a, OpenKind::Edit),
            OpenRequest::new(&a, OpenKind::Diff { staged: false }),
        ]
    );
    assert!(!host.should_quit());
}

#[test]
fn a_deleted_file_has_a_diff_but_nothing_to_edit() {
    let (_dir, root) = repo();
    std::fs::remove_file(root.join("a.txt")).unwrap();
    let (mut host, opened) = ready(&root, "a.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Char('e'));
    assert!(opened.borrow().is_empty());
    assert!(screen(&mut host).contains("not there to edit"));
    key(&mut host, KeyCode::Enter);
    assert_eq!(
        *opened.borrow(),
        [OpenRequest::new(
            root.join("a.txt"),
            OpenKind::Diff { staged: false }
        )]
    );
}

#[test]
fn outside_liska_opening_ends_the_tool_to_be_replaced() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    host.tool_mut().set_opener(|_| Ok(Opened::ReplacePending));
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Enter);
    assert!(host.should_quit());
}

#[test]
fn a_failed_open_request_is_reported() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    host.tool_mut()
        .set_opener(|_| Err(io::Error::other("no such program")));
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::Enter);
    let text = screen(&mut host);
    assert!(text.contains("no such program"), "{text}");
    assert!(!host.should_quit());
}

#[test]
fn the_file_properties_box_offers_diff_and_discard() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, opened) = ready(&root, "a.txt");
    select(&mut host, "a.txt");
    key(&mut host, KeyCode::F(12));
    let text = settle(&mut host, "the properties", |host, _| {
        host.modal().is_some()
    });
    assert!(text.contains("+1 -1"), "{text}");
    // Buttons: Edit, Diff, Revert, Close (selected). Two to the left: Diff.
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Enter);
    assert_eq!(
        *opened.borrow(),
        [OpenRequest::new(
            root.join("a.txt"),
            OpenKind::Diff { staged: false }
        )]
    );

    // Revert leads to the confirmation, and that to the discard.
    key(&mut host, KeyCode::F(12));
    settle(&mut host, "the properties", |host, _| {
        host.modal().is_some()
    });
    key(&mut host, KeyCode::Left);
    key(&mut host, KeyCode::Enter);
    assert!(matches!(host.modal(), Some(ActiveModal::Confirm(_))));
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "a.txt restored", |host, text| {
        !host.tool().is_busy() && text.contains("─ Changes (0)")
    });
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
}

#[test]
fn what_version_one_leaves_out_says_so_and_does_nothing() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let (mut host, opened) = ready(&root, "a.txt");
    // A repository with no upstream counts its commits as ahead: termide
    // would offer Push here, and the log, the whole diff and the stash list.
    let text = settle(&mut host, "the bar", |_, text| text.contains("[s Stage]"));
    for left_out in ["[Log]", "[Push]", "[Diff]", "[Stash"] {
        assert!(!text.contains(left_out), "{left_out}: {text}");
    }
    // Asked for in another way they say why nothing happens.
    host.tool_mut().on_event(
        PanelEvent::GitOperation {
            operation: GitOperationType::Push,
            repo_path: root.clone(),
        },
        &mut HostCtx::default(),
    );
    assert!(opened.borrow().is_empty());
    assert!(!host.tool().is_busy());
    assert!(!host.should_quit());

    // Pull and fetch reach the tool as events only.
    let mut ctx = HostCtx::default();
    let repo_path = root.clone();
    host.tool_mut().on_event(
        PanelEvent::GitOperation {
            operation: GitOperationType::Pull,
            repo_path: repo_path.clone(),
        },
        &mut ctx,
    );
    host.tool_mut().on_event(
        PanelEvent::GitOperation {
            operation: GitOperationType::Fetch,
            repo_path,
        },
        &mut ctx,
    );
    assert!(!host.tool().is_busy());
}

#[test]
fn the_refresh_key_reloads_without_contacting_a_remote() {
    let (_dir, root) = repo();
    // A remote that would be an error to contact.
    git(&root, &["remote", "add", "origin", "ext::false"]);
    let (mut host, _) = ready(&root, "repo (main) *0");
    std::fs::write(root.join("fresh.txt"), "x\n").unwrap();
    host.handle_event(Event::Key(KeyEvent::new(
        KeyCode::Char('r'),
        KeyModifiers::CONTROL,
    )));
    let text = settle(&mut host, "fresh.txt", |_, text| text.contains("fresh.txt"));
    assert!(host.modal().is_none(), "{text}");
    assert!(!root.join(".git/FETCH_HEAD").exists());
}

#[test]
fn changes_made_elsewhere_show_up_by_themselves() {
    let (_dir, root) = repo();
    let (mut host, _) = ready(&root, "repo (main) *0");
    // Let the watcher finish installing before the first change.
    for _ in 0..5 {
        host.tick();
        std::thread::sleep(Duration::from_millis(20));
    }

    // The working tree.
    std::fs::write(root.join("src/appeared.rs"), "x\n").unwrap();
    settle(&mut host, "the new file", |_, text| {
        text.contains("appeared.rs") && text.contains("─ Changes (1)")
    });
    // The index.
    git(&root, &["add", "src/appeared.rs"]);
    settle(&mut host, "the file staged", |_, text| {
        text.contains("Staged Changes (1)") && text.contains("─ Changes (0)")
    });
    // A commit.
    git(&root, &["commit", "-q", "-m", "second"]);
    settle(&mut host, "the commit", |_, text| {
        text.contains("repo (main) *0")
    });
}

#[test]
fn q_quits_but_not_while_a_branch_filter_takes_typing() {
    let (_dir, root) = repo();
    let (mut host, _) = ready(&root, "repo (main) *0");
    // Back to the selectors, open the branch list: typing filters it.
    for _ in 0..4 {
        if marked(&mut host).iter().any(|m| m.starts_with("[main")) {
            break;
        }
        key(&mut host, KeyCode::BackTab);
    }
    assert!(marked(&mut host).iter().any(|m| m.starts_with("[main")));
    key(&mut host, KeyCode::Enter);
    key(&mut host, KeyCode::Char('q'));
    assert!(!host.should_quit());
    key(&mut host, KeyCode::Esc);
    key(&mut host, KeyCode::Esc);
    key(&mut host, KeyCode::Char('q'));
    assert!(host.should_quit());
}

/// `repo()` with a remote: a bare repository beside it as `origin`, with
/// `main` pushed and followed.
fn repo_with_remote() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (dir, root) = repo();
    let parent = root.parent().unwrap().to_path_buf();
    git(
        &parent,
        &["init", "-q", "--bare", "-b", "main", "remote.git"],
    );
    let bare = parent.join("remote.git");
    git(&root, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&root, &["push", "-q", "-u", "origin", "main"]);
    (dir, root, bare)
}

fn commit_file(root: &Path, name: &str) {
    std::fs::write(root.join(name), "x\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", name]);
}

#[test]
fn p_then_u_pushes_and_the_sync_button_counts_what_is_ahead() {
    let (_dir, root, bare) = repo_with_remote();
    commit_file(&root, "b.txt");
    let (mut host, _) = ready(&root, "[Sync ↑1]");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    settle(&mut host, "the push", |host, text| {
        !host.tool().is_busy() && text.contains("Pushed")
    });
    assert_eq!(
        git(&bare, &["rev-parse", "main"]),
        git(&root, &["rev-parse", "HEAD"])
    );
    settle(&mut host, "nothing ahead", |_, text| {
        text.contains("[Sync]")
    });
}

#[test]
fn p_then_d_pulls_and_a_click_on_sync_pulls_then_pushes() {
    use crossterm::event::MouseButton;
    let (dir, root, bare) = repo_with_remote();
    // Someone else pushes.
    let other = dunce::canonicalize(dir.path()).unwrap().join("other");
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "Other"]);
    git(&other, &["config", "user.email", "other@example.com"]);
    commit_file(&other, "theirs.txt");
    git(&other, &["push", "-q"]);
    let (mut host, _) = ready(&root, "[Sync]");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('d'));
    settle(&mut host, "the pull", |host, _| {
        !host.tool().is_busy() && root.join("theirs.txt").exists()
    });
    // A commit of ours, pushed by the button.
    commit_file(&root, "mine.txt");
    git(&root, &["config", "pull.rebase", "false"]);
    settle(&mut host, "one ahead", |_, text| text.contains("[Sync ↑1]"));
    click_on(&mut host, "[Sync ↑1]", 0, MouseButton::Left);
    settle(&mut host, "the sync", |host, text| {
        !host.tool().is_busy() && text.contains("Synced")
    });
    assert_eq!(
        git(&bare, &["rev-parse", "main"]),
        git(&root, &["rev-parse", "HEAD"])
    );
}

#[test]
fn f_fetches_and_the_button_counts_what_waits() {
    let (dir, root, bare) = repo_with_remote();
    let other = dunce::canonicalize(dir.path()).unwrap().join("other");
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "Other"]);
    git(&other, &["config", "user.email", "other@example.com"]);
    commit_file(&other, "theirs.txt");
    git(&other, &["push", "-q"]);
    let (mut host, _) = ready(&root, "[Sync]");
    key(&mut host, KeyCode::Char('f'));
    settle(&mut host, "one behind", |host, text| {
        !host.tool().is_busy() && text.contains("[Sync ↓1]")
    });
    assert!(!root.join("theirs.txt").exists());
}

#[test]
fn a_new_branch_is_published_to_its_remote() {
    let (_dir, root, bare) = repo_with_remote();
    git(&root, &["checkout", "-q", "-b", "topic"]);
    let (mut host, _) = ready(&root, "[Publish]");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    settle(&mut host, "the branch published", |host, text| {
        !host.tool().is_busy() && text.contains("[Sync]")
    });
    assert_eq!(
        git(&bare, &["rev-parse", "topic"]),
        git(&root, &["rev-parse", "HEAD"])
    );
}

#[test]
fn several_remotes_ask_which_one_to_publish_to() {
    let (dir, root, _bare) = repo_with_remote();
    let parent = dunce::canonicalize(dir.path()).unwrap();
    git(
        &parent,
        &["init", "-q", "--bare", "-b", "main", "backup.git"],
    );
    let backup = parent.join("backup.git");
    git(
        &root,
        &["remote", "add", "backup", backup.to_str().unwrap()],
    );
    git(&root, &["checkout", "-q", "-b", "topic"]);
    let (mut host, _) = ready(&root, "[Publish]");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(text.contains("to which remote"), "{text}");
    assert!(text.contains("backup") && text.contains("origin"), "{text}");
    // The second button: the remotes are in git's order, backup then origin.
    key(&mut host, KeyCode::Right);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the branch published", |host, _| {
        !host.tool().is_busy()
            && host.modal().is_none()
            && git(&root, &["branch", "-vv"]).contains("[origin/topic]")
    });
}

#[test]
fn a_refused_push_says_why_in_gits_words() {
    let (dir, root, bare) = repo_with_remote();
    let other = dunce::canonicalize(dir.path()).unwrap().join("other");
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "Other"]);
    git(&other, &["config", "user.email", "other@example.com"]);
    commit_file(&other, "theirs.txt");
    git(&other, &["push", "-q"]);
    commit_file(&root, "mine.txt");
    let (mut host, _) = ready(&root, "[Sync ↑1]");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    let text = settle(&mut host, "the failure", |host, _| host.modal().is_some());
    assert!(text.contains("Push failed"), "{text}");
    assert!(text.contains("rejected"), "{text}");
    // Nothing to sign in to: no shell pane is offered.
    assert!(!text.contains("Run in a shell pane"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_push_that_cannot_sign_in_offers_a_shell_pane() {
    let (_dir, root, _bare) = repo_with_remote();
    // Nothing listens on port 9: ssh fails as it would without a key.
    git(
        &root,
        &["remote", "set-url", "origin", "ssh://git@127.0.0.1:9/x.git"],
    );
    commit_file(&root, "mine.txt");
    let (mut host, _) = ready(&root, "[Sync");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    let text = settle(&mut host, "the failure", |host, _| host.modal().is_some());
    assert!(text.contains("Push failed"), "{text}");
    assert!(text.contains("Run in a shell pane"), "{text}");
}

#[test]
fn commit_and_push_from_the_menu_beside_the_button() {
    use crossterm::event::MouseButton;
    let (_dir, root, bare) = repo_with_remote();
    std::fs::write(root.join("a.txt"), "changed\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "pushed at once");
    key(&mut host, KeyCode::Esc);
    click_on(&mut host, "▾]", 0, MouseButton::Left);
    let text = screen(&mut host);
    assert!(text.contains("Commit & Push"), "{text}");
    assert!(text.contains("Commit & Sync"), "{text}");
    key(&mut host, KeyCode::Down);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the commit pushed", |host, _| {
        !host.tool().is_busy()
            && git(&bare, &["log", "-1", "--format=%s", "main"]).trim() == "pushed at once"
    });
}

#[test]
fn the_more_menu_holds_the_remote_and_the_branch() {
    let (_dir, root, _bare) = repo_with_remote();
    std::fs::write(root.join("a.txt"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('m'));
    let text = screen(&mut host);
    for item in [
        "Remote: sync, pull, push",
        "Fetch",
        "Switch branch",
        "Create branch",
        "Stash changes",
    ] {
        assert!(text.contains(item), "{item}:\n{text}");
    }
}

#[test]
fn b_opens_the_branches_and_a_new_name_makes_one() {
    let (_dir, root) = repo();
    let (mut host, _) = ready(&root, "Changes");
    key(&mut host, KeyCode::Char('b'));
    type_text(&mut host, "topic");
    let text = screen(&mut host);
    assert!(text.contains("+ Create branch topic"), "{text}");
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the new branch", |host, _| {
        !host.tool().is_busy() && git::get_current_branch(&root).as_deref() == Some("topic")
    });
}

#[test]
fn a_branch_picked_from_the_list_is_switched_to() {
    let (_dir, root) = repo();
    git(&root, &["branch", "side"]);
    let (mut host, _) = ready(&root, "Changes");
    key(&mut host, KeyCode::Char('b'));
    type_text(&mut host, "side");
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the switch", |host, text| {
        !host.tool().is_busy() && text.contains("(side)")
    });
    assert_eq!(git::get_current_branch(&root).as_deref(), Some("side"));
}

#[test]
fn changes_in_the_way_of_a_switch_are_stashed_when_the_user_agrees() {
    let (_dir, root) = repo();
    git(&root, &["checkout", "-q", "-b", "side"]);
    std::fs::write(root.join("a.txt"), "side\n").unwrap();
    git(&root, &["commit", "-q", "-am", "side"]);
    git(&root, &["checkout", "-q", "main"]);
    std::fs::write(root.join("a.txt"), "mine\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('b'));
    type_text(&mut host, "side");
    key(&mut host, KeyCode::Enter);
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(text.contains("Stash them and switch"), "{text}");
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the switch", |host, _| {
        !host.tool().is_busy() && git::get_current_branch(&root).as_deref() == Some("side")
    });
    assert_eq!(git::stash_list(&root).len(), 1);
}

#[test]
fn a_pull_with_conflicts_offers_to_abort_the_merge() {
    let (dir, root, bare) = repo_with_remote();
    let other = dunce::canonicalize(dir.path()).unwrap().join("other");
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    git(&other, &["config", "user.name", "Other"]);
    git(&other, &["config", "user.email", "other@example.com"]);
    std::fs::write(other.join("a.txt"), "theirs\n").unwrap();
    git(&other, &["commit", "-q", "-am", "theirs"]);
    git(&other, &["push", "-q"]);
    std::fs::write(root.join("a.txt"), "mine\n").unwrap();
    git(&root, &["commit", "-q", "-am", "mine"]);
    git(&root, &["config", "pull.rebase", "false"]);
    let (mut host, _) = ready(&root, "[Sync");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('d'));
    let text = settle(&mut host, "the failure", |host, _| host.modal().is_some());
    assert!(text.contains("Abort merge"), "{text}");
    // The first button aborts.
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the merge given up", |host, _| {
        !host.tool().is_busy() && remote::stopped(&root).is_none()
    });
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "mine\n"
    );
}

#[test]
fn stash_and_pop_from_the_more_menu() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "changed\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    menu(&mut host, "Stash changes");
    settle(&mut host, "the stash", |host, text| {
        !host.tool().is_busy()
            && git::stash_list(&root).len() == 1
            && text.contains("─ Changes (0)")
    });
    menu(&mut host, "Pop stash");
    settle(&mut host, "the changes back", |host, _| {
        !host.tool().is_busy() && git::stash_list(&root).is_empty()
    });
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "changed\n"
    );
}

#[test]
fn autofetch_is_read_in_minutes_and_off_unless_set() {
    assert_eq!(autofetch(""), None);
    assert_eq!(autofetch("[git]\nautofetch = 0"), None);
    assert_eq!(
        autofetch("[git]\nautofetch = 5"),
        Some(Duration::from_secs(300))
    );
}

#[test]
fn p_opens_the_remote_menu_and_no_capital_letter_acts() {
    let (_dir, root, bare) = repo_with_remote();
    commit_file(&root, "b.txt");
    let before = git(&bare, &["rev-parse", "main"]);
    let (mut host, _) = ready(&root, "[Sync ↑1]");
    let text = screen(&mut host);
    assert!(text.contains("[p Remote]"), "{text}");
    // Caps Lock, or shift: nothing reaches the remote.
    for modifiers in [KeyModifiers::NONE, KeyModifiers::SHIFT] {
        key_with(&mut host, KeyCode::Char('P'), modifiers);
        key_with(&mut host, KeyCode::Char('S'), modifiers);
    }
    for _ in 0..20 {
        host.tick();
    }
    assert!(!host.tool().is_busy());
    assert_eq!(git(&bare, &["rev-parse", "main"]), before);
    key(&mut host, KeyCode::Esc);
    key(&mut host, KeyCode::Char('p'));
    let text = screen(&mut host);
    for item in ["Sync: pull, then push", "Pull ↓", "Push ↑", "Fetch"] {
        assert!(text.contains(item), "{item}:\n{text}");
    }
    // Enter takes the first: sync.
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the sync", |host, text| {
        !host.tool().is_busy() && text.contains("Synced")
    });
}

#[test]
fn commit_and_push_publishes_a_branch_with_no_upstream() {
    use crossterm::event::MouseButton;
    let (_dir, root, bare) = repo_with_remote();
    git(&root, &["checkout", "-q", "-b", "topic"]);
    std::fs::write(root.join("a.txt"), "changed\n").unwrap();
    git(&root, &["add", "a.txt"]);
    let (mut host, _) = ready(&root, "a.txt");
    key(&mut host, KeyCode::Char('c'));
    type_text(&mut host, "on a new branch");
    key(&mut host, KeyCode::Esc);
    click_on(&mut host, "▾]", 0, MouseButton::Left);
    key(&mut host, KeyCode::Down);
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the branch published", |host, _| {
        !host.tool().is_busy()
            && host.modal().is_none()
            && git(&root, &["branch", "-vv"]).contains("[origin/topic]")
    });
    assert_eq!(
        git(&bare, &["log", "-1", "--format=%s", "topic"]).trim(),
        "on a new branch"
    );
}

#[test]
fn a_detached_head_offers_no_publish() {
    let (_dir, root, _bare) = repo_with_remote();
    git(&root, &["checkout", "-q", "--detach"]);
    let (mut host, _) = ready(&root, "Changes");
    let text = screen(&mut host);
    assert!(
        !text.contains("[Publish]") && !text.contains("[Sync"),
        "{text}"
    );
}

#[test]
fn a_branch_with_no_upstream_offers_publish_not_pull() {
    let (_dir, root, _bare) = repo_with_remote();
    git(&root, &["checkout", "-q", "-b", "topic"]);
    let (mut host, _) = ready(&root, "[Publish]");
    key(&mut host, KeyCode::Char('p'));
    let text = screen(&mut host);
    assert!(
        text.contains("Publish branch ↑") && !text.contains("Pull ↓"),
        "{text}"
    );
}

#[test]
fn a_program_in_the_repositorys_settings_is_shown_and_used_once_agreed() {
    let (_dir, root, bare) = repo_with_remote();
    git(&root, &["config", "core.sshCommand", "ssh -i work-key"]);
    commit_file(&root, "b.txt");
    let (mut host, _) = ready(&root, "[Sync ↑1]");
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    let text = settle(&mut host, "the question", |host, _| host.modal().is_some());
    assert!(text.contains("core.sshcommand = ssh -i work-key"), "{text}");
    assert!(
        text.contains("Use it") && text.contains("Run in a shell pane"),
        "{text}"
    );
    assert_ne!(
        git(&bare, &["rev-parse", "main"]),
        git(&root, &["rev-parse", "HEAD"])
    );
    // The first button: use it.
    key(&mut host, KeyCode::Enter);
    settle(&mut host, "the push", |host, _| {
        !host.tool().is_busy()
            && git(&bare, &["rev-parse", "main"]) == git(&root, &["rev-parse", "HEAD"])
    });
    // Asked once: the next push runs.
    commit_file(&root, "c.txt");
    settle(&mut host, "one ahead", |_, text| text.contains("[Sync ↑1]"));
    key(&mut host, KeyCode::Char('p'));
    key(&mut host, KeyCode::Char('u'));
    settle(&mut host, "the second push", |host, _| {
        host.modal().is_none()
            && !host.tool().is_busy()
            && git(&bare, &["rev-parse", "main"]) == git(&root, &["rev-parse", "HEAD"])
    });
}

#[test]
fn a_stash_that_does_not_apply_says_why_in_a_box() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "stashed\n").unwrap();
    git(&root, &["stash", "-q"]);
    std::fs::write(root.join("a.txt"), "in the way\n").unwrap();
    let (mut host, _) = ready(&root, "a.txt");
    menu(&mut host, "Pop stash");
    let text = settle(&mut host, "the error", |host, _| host.modal().is_some());
    assert!(text.contains("Pop stash failed"), "{text}");
    assert!(text.contains("a.txt"), "{text}");
}
