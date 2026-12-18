//! The diff tool against throwaway repositories.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use crossterm::event::KeyCode;

use super::*;
use crate::git::tests::{git, isolate_git, key, repo, screen, settle};
use crate::host::{Host, HostOptions};

fn open(path: &Path, staged: bool) -> Host<DiffTool> {
    isolate_git();
    let tool = DiffTool::open(path, DiffOptions { staged }).unwrap();
    Host::new(tool, &HostOptions { theme: None })
}

#[test]
fn a_modified_file_shows_its_unstaged_changes() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    let mut host = open(&root.join("a.txt"), false);
    let text = screen(&mut host);
    assert!(text.contains("a.txt (not staged)"), "{text}");
    assert!(text.contains("a.txt (+2 -1)"), "{text}");
    assert!(text.contains("|-two"), "{text}");
    assert!(text.contains("|+TWO"), "{text}");
    assert!(text.contains("|+three"), "{text}");
    assert!(text.contains("read-only diff"), "{text}");
}

#[test]
fn staged_shows_the_index_against_head_only() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nSTAGED\n").unwrap();
    git(&root, &["add", "a.txt"]);
    std::fs::write(root.join("a.txt"), "one\nSTAGED\nlater\n").unwrap();

    let mut host = open(&root.join("a.txt"), true);
    let text = screen(&mut host);
    assert!(text.contains("a.txt (staged)"), "{text}");
    assert!(text.contains("|+STAGED"), "{text}");
    assert!(!text.contains("later"), "{text}");

    let mut host = open(&root.join("a.txt"), false);
    let text = screen(&mut host);
    assert!(text.contains("|+later"), "{text}");
    assert!(!text.contains("|+STAGED"), "{text}");
}

#[test]
fn an_untracked_file_shows_as_all_added() {
    let (_dir, root) = repo();
    std::fs::write(root.join("src/new.rs"), "first\nsecond\n").unwrap();
    let mut host = open(&root.join("src/new.rs"), false);
    let text = screen(&mut host);
    assert!(text.contains("src/new.rs (+2 -0)"), "{text}");
    assert!(text.contains("|+first"), "{text}");
    assert!(text.contains("|+second"), "{text}");
    assert!(host.tool().has_changes());
}

#[test]
fn an_untracked_binary_file_is_named_not_dumped() {
    let (_dir, root) = repo();
    std::fs::write(root.join("blob.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    let text = unified(&root, Path::new("blob.bin"), false);
    assert!(text.contains("Binary files"), "{text}");
    let mut host = open(&root.join("blob.bin"), false);
    assert!(screen(&mut host).contains("blob.bin"));
}

#[test]
fn a_deleted_file_shows_as_all_removed() {
    let (_dir, root) = repo();
    std::fs::remove_file(root.join("a.txt")).unwrap();
    let mut host = open(&root.join("a.txt"), false);
    let text = screen(&mut host);
    assert!(text.contains("a.txt (+0 -2)"), "{text}");
    assert!(text.contains("|-one"), "{text}");
    assert!(text.contains("|-two"), "{text}");

    // Staged, and with its folder gone too.
    git(&root, &["rm", "-q", "-r", "src"]);
    assert!(!root.join("src").exists());
    let mut host = open(&root.join("src/lib.rs"), true);
    let text = screen(&mut host);
    let name = Path::new("src").join("lib.rs");
    assert!(
        text.contains(&format!("{} (staged)", name.display())),
        "{text}"
    );
    assert!(text.contains("|-fn main() {}"), "{text}");
}

#[test]
fn a_file_without_changes_says_so() {
    let (_dir, root) = repo();
    let mut host = open(&root.join("a.txt"), false);
    assert!(screen(&mut host).contains("a.txt (not staged): no changes"));
    assert!(!host.tool().has_changes());
    let mut host = open(&root.join("a.txt"), true);
    assert!(screen(&mut host).contains("a.txt (staged): no changes"));
}

#[test]
fn outside_a_repository_it_says_so_and_any_key_closes() {
    isolate_git();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.txt"), "x\n").unwrap();
    let mut host = open(&dir.path().join("x.txt"), false);
    let text = screen(&mut host);
    assert!(text.contains("is not in a git repository"), "{text}");
    host.tick();
    key(&mut host, KeyCode::Char('e'));
    assert!(host.should_quit());
}

#[test]
fn a_directory_is_refused() {
    let (_dir, root) = repo();
    assert!(DiffTool::open(&root.join("src"), DiffOptions { staged: false }).is_err());
}

#[test]
fn the_view_follows_the_file_and_the_index() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let mut host = open(&root.join("a.txt"), false);
    assert!(screen(&mut host).contains("|+TWO"));

    std::fs::write(root.join("a.txt"), "one\ntwo\nmore\n").unwrap();
    let text = settle(&mut host, "the new diff", |_, text| text.contains("|+more"));
    assert!(!text.contains("TWO"), "{text}");

    // Staged: nothing is left unstaged.
    git(&root, &["add", "a.txt"]);
    settle(&mut host, "no changes", |_, text| {
        text.contains("a.txt (not staged): no changes")
    });
}

#[test]
fn the_view_changes_nothing() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    std::fs::write(root.join("src/lib.rs"), "staged\n").unwrap();
    git(&root, &["add", "src/lib.rs"]);
    let before = git(&root, &["status", "--porcelain"]);
    for (file, staged) in [("a.txt", false), ("src/lib.rs", true)] {
        let mut host = open(&root.join(file), staged);
        screen(&mut host);
        // termide's keys for staging, discarding and undoing in a diff
        // of the working tree, on the file header and on a changed line.
        for _ in 0..2 {
            for code in [
                KeyCode::Char('s'),
                KeyCode::Char('u'),
                KeyCode::Char(' '),
                KeyCode::Char('d'),
                KeyCode::Char('x'),
                KeyCode::Backspace,
                KeyCode::Delete,
                KeyCode::Enter,
                KeyCode::Char('y'),
            ] {
                key(&mut host, code);
                if host.modal().is_some() {
                    key(&mut host, KeyCode::Enter);
                }
                host.tick();
            }
            for _ in 0..3 {
                key(&mut host, KeyCode::Down);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        host.tick();
    }
    assert_eq!(git(&root, &["status", "--porcelain"]), before);
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "one\nTWO\n"
    );
}

#[test]
fn e_asks_for_the_file_in_the_editor() {
    let (_dir, root) = repo();
    std::fs::write(root.join("a.txt"), "one\nTWO\n").unwrap();
    let mut host = open(&root.join("a.txt"), false);
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = Rc::clone(&opened);
    host.tool_mut().set_opener(move |request| {
        record.borrow_mut().push(request.clone());
        Ok(Opened::InCore)
    });
    key(&mut host, KeyCode::Char('e'));
    assert_eq!(
        *opened.borrow(),
        [OpenRequest::new(root.join("a.txt"), OpenKind::Edit)]
    );
    assert!(!host.should_quit());
}

#[test]
fn a_path_is_located_through_folders_that_are_gone() {
    let (_dir, root) = repo();
    let found = locate(&root.join("gone/deeper/x.rs")).unwrap();
    assert_eq!(found, (root.clone(), "gone/deeper/x.rs".into()));
    let found = locate(&root.join("src/../a.txt"));
    // `..` is not resolved by text; the file is still found in the repository.
    assert_eq!(found.map(|(repo, _)| repo), Some(root));
}

#[test]
fn an_added_file_keeps_its_last_line_without_a_newline() {
    let text = all_added(Path::new("d/x.txt"), b"a\nb");
    assert_eq!(
        text,
        "diff --git a/d/x.txt b/d/x.txt\nnew file mode 100644\n\
         --- /dev/null\n+++ b/d/x.txt\n@@ -0,0 +1,2 @@\n+a\n+b\n"
    );
    assert!(!all_added(Path::new("e"), b"").contains("@@"));
}
