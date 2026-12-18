use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use ratatui::layout::Direction;

use super::super::test_support::{exiting_test_command, shutdown_test_runtimes};
use crate::api::schema::{Method, Request, ToolOpenKind, ToolOpenParams, ToolStateParams};
use crate::api::schema::{SplitDirection, ToolName, ToolStartParams};
use crate::app::App;
use crate::config::{Config, ShellModeConfig};
use crate::layout::{Node, PaneId};
use crate::tools::{ToolKind, TOOLS_PATH_ENV_VAR};
use crate::workspace::Workspace;

/// A stand-in for `liska-tools`: prints its arguments and stays alive until
/// it is hung up, like a real tool. Tests never depend on the real binary.
struct FakeTools {
    dir: PathBuf,
    script: PathBuf,
    previous: Option<std::ffi::OsString>,
    _guard: MutexGuard<'static, ()>,
}

impl FakeTools {
    fn install() -> Self {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        let guard = LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "liska-fake-tools-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("project")).unwrap();
        let script = dir.join("liska-tools");
        std::fs::write(
            &script,
            "#!/bin/sh\necho \"FAKE_TOOLS $*\"\nexec sleep 600\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let previous = std::env::var_os(TOOLS_PATH_ENV_VAR);
        std::env::set_var(TOOLS_PATH_ENV_VAR, &script);
        Self {
            dir,
            script,
            previous,
            _guard: guard,
        }
    }

    fn project(&self) -> PathBuf {
        self.dir.join("project")
    }

    fn script(&self) -> String {
        self.script.to_string_lossy().into_owned()
    }
}

impl Drop for FakeTools {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var(TOOLS_PATH_ENV_VAR, value),
            None => std::env::remove_var(TOOLS_PATH_ENV_VAR),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An app with one workspace whose single pane sits in the fake project
/// folder. The built-in editor is forced so `$EDITOR` of the machine running
/// the tests cannot change the outcome.
fn app_in(project: &Path) -> (App, PaneId) {
    let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        &Config::default(),
        crate::app::AppPolicy::TEST,
        None,
        api_rx,
        crate::api::EventHub::default(),
    );
    app.state.default_shell = exiting_test_command().into();
    app.state.shell_mode = ShellModeConfig::NonLogin;
    app.state.tools.editor = crate::tools::BUILTIN_EDITOR.into();
    app.state.workspaces = vec![Workspace::test_new("tools")];
    app.state.active = Some(0);
    app.state.selected = 0;
    app.state.ensure_test_terminals();
    let root = app.state.workspaces[0].tabs[0].root_pane;
    set_cwd(&mut app, root, project);
    (app, root)
}

fn set_cwd(app: &mut App, pane: PaneId, cwd: &Path) {
    let terminal_id = app.state.terminal_id_for_pane(0, pane).unwrap();
    app.state.terminals.get_mut(&terminal_id).unwrap().cwd = cwd.to_path_buf();
}

fn call(app: &mut App, method: Method) -> serde_json::Value {
    let response = app.handle_api_request(Request {
        id: "test".into(),
        method,
    });
    serde_json::from_str(&response).unwrap()
}

fn public(app: &App, pane: PaneId) -> String {
    app.public_pane_id(0, pane).unwrap()
}

fn open(app: &mut App, from: PaneId, kind: ToolOpenKind, path: &str) -> serde_json::Value {
    let from_pane_id = public(app, from);
    call(
        app,
        Method::ToolOpen(ToolOpenParams {
            from_pane_id,
            kind,
            line: None,
            staged: false,
            path: path.into(),
        }),
    )
}

fn opened_pane(app: &App, response: &serde_json::Value) -> PaneId {
    let id = response["result"]["open"]["pane"]["pane_id"]
        .as_str()
        .unwrap_or_else(|| panic!("not an open result: {response}"));
    app.parse_pane_id(id).unwrap().1
}

fn open_pane(app: &mut App, from: PaneId, kind: ToolOpenKind, path: &str) -> PaneId {
    let response = open(app, from, kind, path);
    opened_pane(app, &response)
}

fn tool_of(app: &App, pane: PaneId) -> Option<crate::tools::ToolPane> {
    let (ws_idx, state) = app.find_pane(pane)?;
    let _ = ws_idx;
    app.state
        .terminals
        .get(&state.attached_terminal_id)?
        .tool
        .clone()
}

fn pane_count(app: &App) -> usize {
    app.state.workspaces[0]
        .tabs
        .iter()
        .map(|tab| tab.panes.len())
        .sum()
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn files_start(from: Option<String>, path: Option<String>) -> Method {
    Method::ToolStart(ToolStartParams {
        tool: ToolName::Files,
        path,
        from_pane_id: from,
        direction: SplitDirection::Right,
        line: None,
        staged: false,
        focus: true,
    })
}

#[tokio::test]
async fn tool_start_opens_the_tool_in_a_new_pane_in_the_source_panes_folder() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());

    let response = call(&mut app, files_start(None, None));

    assert_eq!(response["result"]["type"], "pane_info", "{response}");
    let pane = app
        .parse_pane_id(response["result"]["pane"]["pane_id"].as_str().unwrap())
        .unwrap()
        .1;
    assert_ne!(pane, root);
    assert_eq!(pane_count(&app), 2);
    assert_eq!(app.state.workspaces[0].focused_pane_id(), Some(pane));
    let project = fake.project().to_string_lossy().into_owned();
    let tool = tool_of(&app, pane).unwrap();
    assert_eq!(tool.kind, ToolKind::Files);
    assert_eq!(
        tool.argv,
        [fake.script(), "files".into(), "--".into(), project]
    );
    assert_eq!(tool.path, fake.project());
    assert_eq!(tool.opened_by, None);
    assert!(tool_of(&app, root).is_none());

    // A git pane split downwards from a named pane, with an explicit folder.
    let from = public(&app, root);
    let response = call(
        &mut app,
        Method::ToolStart(ToolStartParams {
            tool: ToolName::Git,
            path: Some("sub".into()),
            from_pane_id: Some(from),
            direction: SplitDirection::Down,
            line: None,
            staged: false,
            focus: false,
        }),
    );
    let git = app
        .parse_pane_id(response["result"]["pane"]["pane_id"].as_str().unwrap())
        .unwrap()
        .1;
    let tool = tool_of(&app, git).unwrap();
    assert_eq!(tool.kind, ToolKind::Git);
    // A relative path is resolved against the source pane's folder.
    assert_eq!(tool.path, fake.project().join("sub"));
    assert_eq!(app.state.workspaces[0].focused_pane_id(), Some(pane));

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn tool_commands_fail_with_one_line_when_the_tools_binary_is_missing() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    std::env::set_var(TOOLS_PATH_ENV_VAR, fake.dir.join("missing-liska-tools"));

    let response = call(&mut app, files_start(None, None));
    assert_eq!(response["error"]["code"], "tools_not_found");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(message.contains("missing-liska-tools") && !message.contains('\n'));

    let response = open(&mut app, root, ToolOpenKind::Preview, "/tmp/x.md");
    assert_eq!(response["error"]["code"], "tools_not_found");
    assert_eq!(pane_count(&app), 1);

    // edit, view and diff need a file.
    let response = call(
        &mut app,
        Method::ToolStart(ToolStartParams {
            tool: ToolName::View,
            path: None,
            from_pane_id: None,
            direction: SplitDirection::Right,
            line: None,
            staged: false,
            focus: true,
        }),
    );
    assert_eq!(response["error"]["code"], "path_required");
}

#[tokio::test]
async fn first_open_splits_right_and_gives_the_new_pane_about_70_percent() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    let file = fake.project().join("notes.md");

    let response = open(&mut app, root, ToolOpenKind::Edit, file.to_str().unwrap());

    assert_eq!(
        response["result"]["open"]["placement"], "split",
        "{response}"
    );
    assert_eq!(response["result"]["open"]["program"], "edit");
    let pane = opened_pane(&app, &response);
    let Node::Split {
        direction,
        ratio,
        first,
        second,
    } = app.state.workspaces[0].tabs[0].layout.root()
    else {
        panic!("expected a split");
    };
    assert_eq!(*direction, Direction::Horizontal);
    assert!((ratio - 0.3).abs() < 0.001, "caller keeps 30%, got {ratio}");
    assert!(matches!(**first, Node::Pane(id) if id == root));
    assert!(matches!(**second, Node::Pane(id) if id == pane));
    // Focus moves to the opened file.
    assert_eq!(app.state.workspaces[0].focused_pane_id(), Some(pane));
    let tool = tool_of(&app, pane).unwrap();
    assert_eq!(tool.kind, ToolKind::Edit);
    assert_eq!(tool.opened_by, Some(root));
    assert_eq!(
        tool.argv,
        [
            fake.script(),
            "edit".into(),
            "--".into(),
            file.to_string_lossy().into_owned()
        ]
    );

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn later_opens_reuse_the_remembered_pane_in_place() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    let first = open(&mut app, root, ToolOpenKind::Edit, "a.rs");
    let pane = opened_pane(&app, &first);
    let pane_id_text = public(&app, pane);

    let second = open(&mut app, root, ToolOpenKind::Preview, "b.md");

    assert_eq!(second["result"]["open"]["placement"], "reused", "{second}");
    assert_eq!(second["result"]["open"]["program"], "view");
    // Same pane, same id, same layout: only the program changed.
    assert_eq!(second["result"]["open"]["pane"]["pane_id"], pane_id_text);
    assert_eq!(pane_count(&app), 2);
    let tool = tool_of(&app, pane).unwrap();
    assert_eq!(tool.kind, ToolKind::View);
    assert_eq!(tool.path, fake.project().join("b.md"));
    assert_eq!(tool.opened_by, Some(root));
    assert_eq!(app.state.workspaces[0].focused_pane_id(), Some(pane));

    // The replaced program's exit must not close the reused pane.
    assert_eq!(
        app.pending_worktree_remove_runtime_exits.get(&pane),
        Some(&1)
    );
    app.handle_internal_event(crate::events::AppEvent::PaneDied {
        pane_id: pane,
        exit_reason: crate::platform::ChildExitReason::Exited,
    });
    assert!(app.find_pane(pane).is_some());
    assert!(app.pending_worktree_remove_runtime_exits.is_empty());
    // ...while the new program's own exit closes it as for any tool pane.
    app.handle_internal_event(crate::events::AppEvent::PaneDied {
        pane_id: pane,
        exit_reason: crate::platform::ChildExitReason::Exited,
    });
    assert!(app.find_pane(pane).is_none());

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn the_new_program_really_runs_in_the_reused_pane() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    let first = open(&mut app, root, ToolOpenKind::Edit, "a.rs");
    let pane = opened_pane(&app, &first);
    open(&mut app, root, ToolOpenKind::Diff, "b.rs");

    let terminal_id = app.state.terminal_id_for_pane(0, pane).unwrap();
    let expected = format!(
        "FAKE_TOOLS diff -- {}",
        fake.project().join("b.rs").display()
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let text = app
            .terminal_runtimes
            .get(&terminal_id)
            .unwrap()
            .recent_unwrapped_text(10);
        if text.contains(&expected) {
            assert!(!text.contains("FAKE_TOOLS edit"), "old screen kept: {text}");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "reused pane never showed the new tool; saw: {text:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn a_pane_the_caller_did_not_open_is_never_reused() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    // Opened by `root`.
    let by_root = open_pane(&mut app, root, ToolOpenKind::Edit, "a.rs");
    // A tool pane nobody "opened": started directly.
    let from = public(&app, root);
    let started = call(&mut app, files_start(Some(from), None));
    let files = app
        .parse_pane_id(started["result"]["pane"]["pane_id"].as_str().unwrap())
        .unwrap()
        .1;

    // The file manager opens its first file: neither existing tool pane is its.
    let response = open(&mut app, files, ToolOpenKind::Edit, "b.rs");
    assert_eq!(
        response["result"]["open"]["placement"], "split",
        "{response}"
    );
    let by_files = opened_pane(&app, &response);
    assert!(by_files != by_root && by_files != files);
    assert_eq!(
        tool_of(&app, by_root).unwrap().path,
        fake.project().join("a.rs")
    );
    assert_eq!(tool_of(&app, files).unwrap().kind, ToolKind::Files);
    assert_eq!(pane_count(&app), 4);

    // Each caller keeps reusing only its own pane.
    let response = open(&mut app, root, ToolOpenKind::Edit, "c.rs");
    assert_eq!(response["result"]["open"]["placement"], "reused");
    assert_eq!(opened_pane(&app, &response), by_root);
    assert_eq!(
        tool_of(&app, by_files).unwrap().path,
        fake.project().join("b.rs")
    );
    let response = open(&mut app, files, ToolOpenKind::Edit, "d.rs");
    assert_eq!(opened_pane(&app, &response), by_files);
    assert_eq!(
        tool_of(&app, by_root).unwrap().path,
        fake.project().join("c.rs")
    );
    assert_eq!(pane_count(&app), 4);

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn open_splits_again_when_the_remembered_pane_is_gone() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    let first = open_pane(&mut app, root, ToolOpenKind::Edit, "a.rs");
    let target = crate::api::schema::PaneTarget {
        pane_id: public(&app, first),
    };
    let closed = call(&mut app, Method::PaneClose(target));
    assert!(closed.get("error").is_none(), "{closed}");
    assert_eq!(pane_count(&app), 1);

    let response = open(&mut app, root, ToolOpenKind::Edit, "b.rs");

    assert_eq!(
        response["result"]["open"]["placement"], "split",
        "{response}"
    );
    let second = opened_pane(&app, &response);
    assert_ne!(second, first);
    assert_eq!(pane_count(&app), 2);

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn an_editor_with_unsaved_changes_is_kept_and_the_file_opens_in_a_tab_beside_it() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    // A later tab, to prove the new tab lands next to the editor's tab and
    // not at the end.
    app.state.workspaces[0].test_add_tab(Some("last"));
    app.state.ensure_test_terminals();
    let editor = open_pane(&mut app, root, ToolOpenKind::Edit, "a.rs");
    let state_pane = public(&app, editor);
    let dirty = call(
        &mut app,
        Method::ToolState(ToolStateParams {
            pane_id: state_pane,
            dirty: true,
        }),
    );
    assert_eq!(dirty["result"]["type"], "ok", "{dirty}");

    let response = open(&mut app, root, ToolOpenKind::Edit, "b.rs");

    assert_eq!(
        response["result"]["open"]["placement"], "new_tab",
        "{response}"
    );
    let in_tab = opened_pane(&app, &response);
    let ws = &app.state.workspaces[0];
    assert_eq!(ws.tabs.len(), 3);
    assert_eq!(ws.find_tab_index_for_pane(editor), Some(0));
    assert_eq!(ws.find_tab_index_for_pane(in_tab), Some(1));
    assert_eq!(ws.tabs[2].custom_name.as_deref(), Some("last"));
    assert_eq!(ws.active_tab_index(), 1);
    // The dirty editor was not touched.
    let kept = tool_of(&app, editor).unwrap();
    assert!(kept.dirty);
    assert_eq!(kept.path, fake.project().join("a.rs"));
    assert_eq!(
        tool_of(&app, in_tab).unwrap().path,
        fake.project().join("b.rs")
    );

    // The pane in the new tab is now the remembered one and is clean, so the
    // next open reuses it. The dirty editor still stays.
    let response = open(&mut app, root, ToolOpenKind::Edit, "c.rs");
    assert_eq!(response["result"]["open"]["placement"], "reused");
    assert_eq!(opened_pane(&app, &response), in_tab);
    assert!(tool_of(&app, editor).unwrap().dirty);

    // Once saved, a pane may be replaced again.
    let state_pane = public(&app, editor);
    let clean = call(
        &mut app,
        Method::ToolState(ToolStateParams {
            pane_id: state_pane,
            dirty: false,
        }),
    );
    assert_eq!(clean["result"]["type"], "ok");
    assert!(tool_of(&app, editor).unwrap().replaceable());

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn an_external_editor_gets_the_path_as_one_argument_and_a_new_tab_per_file() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    // The fake script doubles as the "editor"; the setting carries options
    // and a quoted argument, and nothing in it is expanded by a shell.
    app.state.tools.editor = format!("{} --wait 'two words' $HOME", fake.script());
    let file = fake.project().join("my file; rm -rf x.txt");

    let response = open(&mut app, root, ToolOpenKind::Edit, file.to_str().unwrap());

    assert_eq!(
        response["result"]["open"]["placement"], "split",
        "{response}"
    );
    assert_eq!(response["result"]["open"]["program"], "external_editor");
    let first = opened_pane(&app, &response);
    let tool = tool_of(&app, first).unwrap();
    assert_eq!(tool.kind, ToolKind::ExternalEditor);
    assert_eq!(
        tool.argv,
        [
            fake.script(),
            "--wait".into(),
            "two words".into(),
            "$HOME".into(),
            file.to_string_lossy().into_owned()
        ]
    );

    // An external editor cannot be told to switch file: next file, new tab.
    let response = open(&mut app, root, ToolOpenKind::Edit, "b.rs");
    assert_eq!(
        response["result"]["open"]["placement"], "new_tab",
        "{response}"
    );
    let second = opened_pane(&app, &response);
    assert_eq!(app.state.workspaces[0].tabs.len(), 2);
    assert_eq!(tool_of(&app, first).unwrap().argv.last(), tool.argv.last());
    // ...and so is the one after, even for a preview.
    let response = open(&mut app, root, ToolOpenKind::Preview, "c.md");
    assert_eq!(
        response["result"]["open"]["placement"], "new_tab",
        "{response}"
    );
    assert_eq!(response["result"]["open"]["program"], "view");
    assert_eq!(app.state.workspaces[0].tabs.len(), 3);
    assert_eq!(
        tool_of(&app, second).unwrap().kind,
        ToolKind::ExternalEditor
    );

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn open_kinds_choose_the_program_and_pass_line_and_staged() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    let from_pane_id = public(&app, root);
    let request = |app: &mut App, kind, line, staged| {
        let response = call(
            app,
            Method::ToolOpen(ToolOpenParams {
                from_pane_id: from_pane_id.clone(),
                kind,
                line,
                staged,
                path: "/repo/-x.rs".into(),
            }),
        );
        response["result"]["open"]["argv"]
            .as_array()
            .unwrap_or_else(|| panic!("{response}"))
            .iter()
            .skip(1)
            .map(|word| word.as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };

    assert_eq!(
        request(&mut app, ToolOpenKind::Edit, Some(42), true),
        args(&["edit", "--line", "42", "--", "/repo/-x.rs"])
    );
    assert_eq!(
        request(&mut app, ToolOpenKind::Preview, Some(42), true),
        args(&["view", "--", "/repo/-x.rs"])
    );
    assert_eq!(
        request(&mut app, ToolOpenKind::Diff, None, true),
        args(&["diff", "--staged", "--", "/repo/-x.rs"])
    );
    assert_eq!(
        request(&mut app, ToolOpenKind::Diff, None, false),
        args(&["diff", "--", "/repo/-x.rs"])
    );

    shutdown_test_runtimes(&mut app);
}

#[tokio::test]
async fn open_and_tool_state_only_accept_panes_that_exist() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());

    let response = call(
        &mut app,
        Method::ToolOpen(ToolOpenParams {
            from_pane_id: "nope-99".into(),
            kind: ToolOpenKind::Edit,
            line: None,
            staged: false,
            path: "/etc/hosts".into(),
        }),
    );
    assert_eq!(response["error"]["code"], "pane_not_found", "{response}");
    assert_eq!(pane_count(&app), 1);

    let response = call(
        &mut app,
        Method::ToolState(ToolStateParams {
            pane_id: "nope-99".into(),
            dirty: true,
        }),
    );
    assert_eq!(response["error"]["code"], "pane_not_found");

    // A tool run by hand in a shell pane reports too; that is accepted and
    // marks nothing.
    let state_pane = public(&app, root);
    let response = call(
        &mut app,
        Method::ToolState(ToolStateParams {
            pane_id: state_pane,
            dirty: true,
        }),
    );
    assert_eq!(response["result"]["type"], "ok");
    assert!(tool_of(&app, root).is_none());

    let response = open(&mut app, root, ToolOpenKind::Edit, "");
    assert_eq!(response["error"]["code"], "path_required");
}

#[tokio::test]
async fn an_invalid_editor_setting_is_reported_and_opens_nothing() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    app.state.tools.editor = "vim 'unterminated".into();

    let response = open(&mut app, root, ToolOpenKind::Edit, "a.rs");

    assert_eq!(response["error"]["code"], "editor_invalid", "{response}");
    assert_eq!(pane_count(&app), 1);
    // Preview and diff do not use the editor rule.
    let response = open(&mut app, root, ToolOpenKind::Preview, "a.md");
    assert_eq!(response["result"]["open"]["program"], "view", "{response}");

    shutdown_test_runtimes(&mut app);
}

fn restore_snapshot(
    snapshot: &crate::persist::SessionSnapshot,
) -> (
    Vec<Workspace>,
    std::collections::HashMap<crate::terminal::TerminalId, crate::terminal::TerminalState>,
    std::collections::HashMap<crate::terminal::TerminalId, crate::terminal::TerminalRuntime>,
) {
    let (events, _events_rx) = tokio::sync::mpsc::channel(64);
    crate::persist::restore(
        snapshot,
        None,
        24,
        80,
        4096,
        "/bin/sh",
        ShellModeConfig::NonLogin,
        false,
        events,
        std::sync::Arc::new(tokio::sync::Notify::new()),
        std::sync::Arc::new(crate::render_signal::RenderSignal::new()),
    )
}

#[tokio::test]
async fn tool_panes_round_trip_through_the_snapshot_and_are_rerun_on_restore() {
    let fake = FakeTools::install();
    let (mut app, root) = app_in(&fake.project());
    let started = call(&mut app, files_start(None, None));
    assert_eq!(started["result"]["type"], "pane_info", "{started}");
    let editor = open_pane(&mut app, root, ToolOpenKind::Edit, "a.rs");
    let state_pane = public(&app, editor);
    call(
        &mut app,
        Method::ToolState(ToolStateParams {
            pane_id: state_pane,
            dirty: true,
        }),
    );

    let snapshot = crate::persist::capture(
        &app.state.workspaces,
        &app.state.terminals,
        &app.terminal_runtimes,
        app.state.active,
        app.state.selected,
    );
    let json = serde_json::to_value(&snapshot).unwrap();
    shutdown_test_runtimes(&mut app);

    let panes = json["workspaces"][0]["tabs"][0]["panes"]
        .as_object()
        .unwrap();
    let mut saved: Vec<_> = panes
        .values()
        .filter_map(|pane| pane.get("tool"))
        .map(|tool| {
            assert!(tool.get("dirty").is_none() && tool.get("opened_by").is_none());
            (
                tool["kind"].as_str().unwrap().to_string(),
                tool["path"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    saved.sort();
    let project = fake.project();
    assert_eq!(
        saved,
        [
            (
                "edit".to_string(),
                project.join("a.rs").to_string_lossy().into_owned()
            ),
            ("files".to_string(), project.to_string_lossy().into_owned()),
        ]
    );
    // The shell pane carries no tool entry at all.
    assert_eq!(
        panes
            .values()
            .filter(|pane| pane.get("tool").is_none())
            .count(),
        1
    );

    let snapshot: crate::persist::SessionSnapshot = serde_json::from_value(json).unwrap();
    let (workspaces, terminals, runtimes) = restore_snapshot(&snapshot);

    assert_eq!(workspaces[0].tabs[0].panes.len(), 3);
    let mut kinds = Vec::new();
    for terminal in terminals.values() {
        let Some(tool) = &terminal.tool else { continue };
        kinds.push(tool.kind);
        // Neither the unsaved-changes flag nor the opener survives a restart.
        assert!(!tool.dirty && tool.opened_by.is_none());
        assert_eq!(terminal.launch_argv.as_ref(), Some(&tool.argv));
        let expected = format!("FAKE_TOOLS {}", tool.argv[1..].join(" "));
        let runtime = &runtimes[&terminal.id];
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !runtime.recent_unwrapped_text(10).contains(&expected) {
            assert!(
                std::time::Instant::now() < deadline,
                "restored tool pane did not rerun `{expected}`; saw {:?}",
                runtime.recent_unwrapped_text(10)
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }
    kinds.sort_by_key(|kind| format!("{kind:?}"));
    assert_eq!(kinds, [ToolKind::Edit, ToolKind::Files]);
    for (_, runtime) in runtimes {
        runtime.shutdown();
    }
}

#[tokio::test]
async fn snapshots_from_before_tool_panes_still_load_and_restore_as_shells() {
    let fake = FakeTools::install();
    let (mut app, _root) = app_in(&fake.project());
    call(&mut app, files_start(None, None));
    let snapshot = crate::persist::capture(
        &app.state.workspaces,
        &app.state.terminals,
        &app.terminal_runtimes,
        app.state.active,
        app.state.selected,
    );
    shutdown_test_runtimes(&mut app);
    // What an older Liska wrote: the same snapshot without any `tool` key.
    let mut json = serde_json::to_value(&snapshot).unwrap();
    for pane in json["workspaces"][0]["tabs"][0]["panes"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        pane.as_object_mut().unwrap().remove("tool");
    }
    assert!(!json.to_string().contains("\"tool\""));

    let old: crate::persist::SessionSnapshot = serde_json::from_value(json).unwrap();
    let (workspaces, terminals, runtimes) = restore_snapshot(&old);

    assert_eq!(workspaces[0].tabs[0].panes.len(), 2);
    assert_eq!(terminals.len(), 2);
    assert!(terminals.values().all(|terminal| terminal.tool.is_none()));
    assert_eq!(runtimes.len(), 2);
    for (_, runtime) in runtimes {
        runtime.shutdown();
    }
}

#[tokio::test]
async fn a_tool_pane_whose_program_is_gone_restores_as_a_shell() {
    let fake = FakeTools::install();
    let (mut app, _root) = app_in(&fake.project());
    call(&mut app, files_start(None, None));
    let snapshot = crate::persist::capture(
        &app.state.workspaces,
        &app.state.terminals,
        &app.terminal_runtimes,
        app.state.active,
        app.state.selected,
    );
    shutdown_test_runtimes(&mut app);
    std::fs::remove_file(&fake.script).unwrap();

    let (workspaces, terminals, runtimes) = restore_snapshot(&snapshot);

    assert_eq!(workspaces[0].tabs[0].panes.len(), 2);
    assert_eq!(runtimes.len(), 2);
    assert!(terminals.values().all(|terminal| terminal.tool.is_none()));
    for (_, runtime) in runtimes {
        runtime.shutdown();
    }
}

#[tokio::test]
async fn every_pane_gets_the_config_path_next_to_the_binary_path_and_pane_id() {
    let fake = FakeTools::install();
    let (mut app, _root) = app_in(&fake.project());
    // A stand-in tool that prints the contract's environment instead.
    std::fs::write(
        &fake.script,
        "#!/bin/sh\necho \"CFG=$LISKA_CONFIG_PATH BIN=$LISKA_BIN_PATH PANE=$LISKA_PANE_ID END\"\nexec sleep 600\n",
    )
    .unwrap();

    let started = call(&mut app, files_start(None, None));
    let pane_id = started["result"]["pane"]["pane_id"].as_str().unwrap();
    let pane = app.parse_pane_id(pane_id).unwrap().1;
    let terminal_id = app.state.terminal_id_for_pane(0, pane).unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let text = loop {
        let text = app
            .terminal_runtimes
            .get(&terminal_id)
            .unwrap()
            .recent_unwrapped_text(10);
        if text.contains("END") {
            break text;
        }
        assert!(std::time::Instant::now() < deadline, "no output: {text:?}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let config = crate::tools::absolute_config_path();
    assert!(config.is_absolute());
    assert!(
        text.contains(&format!("CFG={} ", config.display())),
        "{text}"
    );
    assert!(text.contains(&format!("PANE={pane_id} ")), "{text}");
    assert!(!text.contains("BIN= "), "LISKA_BIN_PATH missing: {text}");

    shutdown_test_runtimes(&mut app);
}
