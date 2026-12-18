//! `liska files|git|edit|view|diff`, `liska open` and `liska tool-state`,
//! driven through the real binary with a stand-in for `liska-tools`.

use std::os::unix::fs::PermissionsExt;

use super::harness::*;

struct ToolsCase {
    base: PathBuf,
    fake_tools: PathBuf,
    socket: PathBuf,
}

impl ToolsCase {
    fn new() -> Self {
        let base = unique_test_dir();
        fs::create_dir_all(base.join("work")).unwrap();
        let fake_tools = base.join("liska-tools");
        fs::write(
            &fake_tools,
            "#!/bin/sh\necho \"FAKE_TOOLS $*\"\necho \"CFG=$LISKA_CONFIG_PATH\"\n",
        )
        .unwrap();
        fs::set_permissions(&fake_tools, fs::Permissions::from_mode(0o755)).unwrap();
        let socket = base.join("liska.sock");
        Self {
            base,
            fake_tools,
            socket,
        }
    }

    fn work(&self) -> PathBuf {
        self.base.join("work")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_liska"));
        command
            .args(args)
            .current_dir(self.work())
            .env("LISKA_SOCKET_PATH", &self.socket)
            .env("LISKA_TOOLS_PATH", &self.fake_tools)
            .env("XDG_CONFIG_HOME", self.base.join("config"))
            .env_remove("LISKA_CONFIG_PATH")
            .env_remove("LISKA_PANE_ID");
        command
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.command(args).output().unwrap()
    }

    /// Answers one CLI request on the socket and returns the request.
    fn serve_one(&self, response: &'static str) -> thread::JoinHandle<serde_json::Value> {
        let listener = UnixListener::bind(&self.socket).unwrap();
        thread::spawn(move || {
            let (mut stream, line) = accept_fake_cli_operation(&listener);
            stream.write_all(response.as_bytes()).unwrap();
            stream.write_all(b"\n").unwrap();
            stream.flush().unwrap();
            serde_json::from_str(&line).unwrap()
        })
    }
}

impl Drop for ToolsCase {
    fn drop(&mut self) {
        cleanup_test_base(&self.base);
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn tool_commands_are_listed_and_explain_themselves() {
    let case = ToolsCase::new();
    let root = text(&case.run(&["--help"]).stdout);
    assert!(root.contains("liska files|git [path]"), "{root}");
    assert!(root.contains("liska edit|view|diff <file>"), "{root}");
    for name in ["files", "git", "edit", "view", "diff", "open", "tool-state"] {
        let help = case.run(&[name, "--help"]);
        assert!(
            help.status.success(),
            "{name} --help: {}",
            text(&help.stderr)
        );
    }
    let files = text(&case.run(&["files", "--help"]).stdout);
    assert!(files.contains("--new-pane") && files.contains("--direction"));
    let open = text(&case.run(&["open", "--help"]).stdout);
    assert!(open.contains("--from-pane") && open.contains("$VISUAL"));
    assert!(
        open.contains("Liska server"),
        "open help must say whose environment the editor rule reads:\n{open}"
    );
}

#[test]
fn a_tool_command_replaces_itself_with_liska_tools_in_the_same_terminal() {
    let case = ToolsCase::new();

    let output = case.run(&["edit", "--line", "9", "notes.md"]);

    let stdout = text(&output.stdout);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let file = case.work().join("notes.md");
    assert!(
        stdout.contains(&format!("FAKE_TOOLS edit --line 9 -- {}", file.display())),
        "{stdout}"
    );
    // Outside Liska the tool still learns where Liska's config file is.
    let config = stdout
        .lines()
        .find_map(|line| line.strip_prefix("CFG="))
        .unwrap();
    assert!(Path::new(config).is_absolute(), "{stdout}");
    assert!(config.ends_with("config.toml"), "{stdout}");

    // No path: the tool starts in the shell's own folder.
    assert!(text(&case.run(&["files"]).stdout).contains("FAKE_TOOLS files\n"));
    // A path that looks like an option is passed as a path.
    let dashed = text(&case.run(&["view", "--", "-n"]).stdout);
    assert!(
        dashed.contains(&format!(
            "FAKE_TOOLS view -- {}",
            case.work().join("-n").display()
        )),
        "{dashed}"
    );
}

#[test]
fn new_pane_without_a_server_runs_the_tool_in_the_current_terminal() {
    let case = ToolsCase::new();

    let output = case.run(&["git", "--new-pane", "--direction", "down"]);

    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("FAKE_TOOLS git\n"));
}

#[test]
fn a_missing_tools_binary_is_one_clear_line() {
    let case = ToolsCase::new();
    let missing = case.base.join("nowhere").join("liska-tools");

    let output = case
        .command(&["files"])
        .env("LISKA_TOOLS_PATH", &missing)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert_eq!(stderr.trim_end().lines().count(), 1, "{stderr}");
    assert!(stderr.contains("liska-tools not found at"), "{stderr}");
    assert!(stderr.contains(&missing.display().to_string()), "{stderr}");
    assert!(stderr.contains("LISKA_TOOLS_PATH"), "{stderr}");
}

#[test]
fn new_pane_asks_the_server_and_names_the_calling_pane() {
    let case = ToolsCase::new();
    let server = case.serve_one(r#"{"id":"cli:tool:start","result":{"type":"ok"}}"#);

    let output = case
        .command(&["files", "--new-pane", "sub"])
        .env("LISKA_PANE_ID", "w7-3")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!text(&output.stdout).contains("FAKE_TOOLS"));
    let request = server.join().unwrap();
    assert_eq!(request["method"], "tool.start");
    assert_eq!(
        request["params"],
        serde_json::json!({
            "tool": "files",
            "path": case.work().join("sub"),
            "from_pane_id": "w7-3",
            "direction": "right",
            "focus": true,
        })
    );
}

#[test]
fn open_and_tool_state_send_the_contract_requests() {
    let case = ToolsCase::new();
    let server = case.serve_one(r#"{"id":"cli:tool:open","result":{"type":"ok"}}"#);
    let output = case.run(&[
        "open",
        "--from-pane",
        "w7-3",
        "--kind",
        "diff",
        "--staged",
        "src/main.rs",
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let request = server.join().unwrap();
    assert_eq!(request["method"], "tool.open");
    assert_eq!(
        request["params"],
        serde_json::json!({
            "from_pane_id": "w7-3",
            "kind": "diff",
            "staged": true,
            "path": case.work().join("src/main.rs"),
        })
    );
    fs::remove_file(&case.socket).unwrap();

    let server = case.serve_one(r#"{"id":"cli:tool:state","result":{"type":"ok"}}"#);
    let output = case.run(&["tool-state", "--pane", "w7-4", "--dirty", "true"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let request = server.join().unwrap();
    assert_eq!(request["method"], "tool.state");
    assert_eq!(
        request["params"],
        serde_json::json!({"pane_id": "w7-4", "dirty": true})
    );

    // Bad command lines never reach the server.
    fs::remove_file(&case.socket).unwrap();
    for args in [
        &["open", "src/main.rs"][..],
        &["open", "--from-pane", "w7-3", "--kind", "run", "x"],
        &["tool-state", "--pane", "w7-4", "--dirty", "perhaps"],
        &["edit"],
    ] {
        assert_eq!(case.run(args).status.code(), Some(2), "{args:?}");
    }
}

/// Whether the pane's recent output, with soft wraps joined, contains `text`.
fn pane_shows(socket: &Path, pane_id: &str, text: &str) -> bool {
    let output = run_cli(
        socket,
        &["pane", "read", pane_id, "--source", "recent-unwrapped"],
    );
    output.status.success() && String::from_utf8_lossy(&output.stdout).contains(text)
}

fn pane_ids(socket: &Path, workspace_id: &str) -> Vec<String> {
    let list = run_cli_json(socket, &["pane", "list", "--workspace", workspace_id]);
    list["result"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pane| pane["pane_id"].as_str().unwrap().to_string())
        .collect()
}

/// The whole path through a real server: a tool pane from the CLI, a first
/// open that splits, a second open that restarts the same pane, the old
/// program's exit not closing that pane, and the pane closing when the tool
/// in it quits.
#[test]
fn a_running_server_opens_reuses_and_closes_tool_panes() {
    let base = unique_test_dir();
    let config_home = base.join("config");
    let runtime_dir = base.join("runtime");
    let socket = runtime_dir.join("liska.sock");
    let work = base.join("work");
    fs::create_dir_all(&work).unwrap();
    let fake_tools = base.join("liska-tools");
    // `view` quits after a moment, like a tool the user closed; the others
    // stay until they are hung up.
    fs::write(
        &fake_tools,
        "#!/bin/sh\necho \"FAKE_TOOLS $* IN=$LISKA_PANE_ID\"\nif [ \"$1\" = view ]; then sleep 1; exit 0; fi\nexec sleep 600\n",
    )
    .unwrap();
    fs::set_permissions(&fake_tools, fs::Permissions::from_mode(0o755)).unwrap();
    let config = format!(
        "onboarding = false\n[tools]\npath = \"{}\"\neditor = \"builtin\"\n",
        fake_tools.display()
    );
    let liska = spawn_liska_with_config(&config_home, &runtime_dir, &socket, None, &config);
    wait_for_socket(&socket, Duration::from_secs(5));
    let created = run_cli_json(
        &socket,
        &["workspace", "create", "--cwd", work.to_str().unwrap()],
    );
    let workspace_id = created["result"]["workspace"]["workspace_id"]
        .as_str()
        .unwrap()
        .to_string();
    let shell = created["result"]["root_pane"]["pane_id"]
        .as_str()
        .unwrap()
        .to_string();

    // `liska files --new-pane` from the shell pane.
    let started = run_cli_json(&socket, &["files", "--new-pane", "--from-pane", &shell]);
    let files = started["result"]["pane"]["pane_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        wait_until(Duration::from_secs(5), Duration::from_millis(50), || {
            pane_shows(
                &socket,
                &files,
                &format!("FAKE_TOOLS files -- {}", work.display()),
            )
        }),
        "the file manager did not start in the shell pane's folder"
    );

    // First open from the file manager: a new pane.
    let first = run_cli_json_in_dir(&socket, &["open", "--from-pane", &files, "a.txt"], &work);
    assert_eq!(first["result"]["open"]["placement"], "split", "{first}");
    let editor = first["result"]["open"]["pane"]["pane_id"]
        .as_str()
        .unwrap()
        .to_string();
    let expected = format!(
        "FAKE_TOOLS edit -- {} IN={editor}",
        work.join("a.txt").display()
    );
    assert!(
        wait_until(Duration::from_secs(5), Duration::from_millis(50), || {
            pane_shows(&socket, &editor, &expected)
        }),
        "the editor pane did not run the editor"
    );
    assert_eq!(pane_ids(&socket, &workspace_id).len(), 3);

    // Second open: the same pane runs the new command.
    let second = run_cli_json_in_dir(
        &socket,
        &[
            "open",
            "--from-pane",
            &files,
            "--kind",
            "diff",
            "--staged",
            "b.txt",
        ],
        &work,
    );
    assert_eq!(second["result"]["open"]["placement"], "reused", "{second}");
    assert_eq!(second["result"]["open"]["pane"]["pane_id"], editor.as_str());
    let expected = format!(
        "FAKE_TOOLS diff --staged -- {} IN={editor}",
        work.join("b.txt").display()
    );
    assert!(
        wait_until(Duration::from_secs(5), Duration::from_millis(50), || {
            pane_shows(&socket, &editor, &expected)
        }),
        "the reused pane did not run the new command"
    );
    assert!(!pane_shows(&socket, &editor, "FAKE_TOOLS edit"));
    // The replaced program has exited by now; its exit must not take the
    // reused pane with it.
    thread::sleep(Duration::from_millis(700));
    assert_eq!(
        pane_ids(&socket, &workspace_id),
        [shell.clone(), files.clone(), editor.clone()]
    );

    // A dirty editor is kept; the file goes to a new tab.
    run_cli_json_in_dir(&socket, &["open", "--from-pane", &files, "c.txt"], &work);
    run_cli_json(
        &socket,
        &["tool-state", "--pane", &editor, "--dirty", "true"],
    );
    let third = run_cli_json_in_dir(
        &socket,
        &["open", "--from-pane", &files, "--kind", "preview", "d.md"],
        &work,
    );
    assert_eq!(third["result"]["open"]["placement"], "new_tab", "{third}");
    let viewer = third["result"]["open"]["pane"]["pane_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(
        third["result"]["open"]["pane"]["tab_id"],
        first["result"]["open"]["pane"]["tab_id"]
    );
    assert!(pane_shows(&socket, &editor, "c.txt"));

    // The viewer quits by itself: only its pane (and so its tab) goes away.
    assert!(
        wait_until(Duration::from_secs(8), Duration::from_millis(100), || {
            !pane_ids(&socket, &workspace_id).contains(&viewer)
        }),
        "a tool pane must close when its tool exits"
    );
    assert_eq!(
        pane_ids(&socket, &workspace_id),
        [shell, files.clone(), editor]
    );

    // Only existing panes may ask.
    let refused = run_cli(&socket, &["open", "--from-pane", "nope-1", "/etc/hosts"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("pane_not_found"));

    cleanup_spawned_liska(liska, base);
}
