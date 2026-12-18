//! `liska files|git|edit|view|diff`, `liska open` and `liska tool-state`.
//!
//! The tool commands start the `liska-tools` binary. Without `--new-pane`
//! they replace this process with the tool in the current terminal, so a
//! shell pane becomes the tool until it quits. With `--new-pane` they ask the
//! server for a new pane; when no server is running the tool starts in the
//! current terminal instead.
//!
//! `open` and `tool-state` are what the tools themselves run to talk to the
//! core (see tools/CORE_CONTRACT.md).

use std::path::{Path, PathBuf};

use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::api::client::{ApiClient, ApiClientError};
use crate::api::schema::{
    Method, Request, SplitDirection, ToolName, ToolOpenKind, ToolOpenParams, ToolStartParams,
    ToolStateParams,
};
use crate::tools::{BuiltinTool, ToolKind};

const TOOL_COMMANDS: [(&str, ToolName, &str); 5] = [
    ("files", ToolName::Files, "Open the file manager"),
    ("git", ToolName::Git, "Open the git status tool"),
    ("edit", ToolName::Edit, "Edit a file"),
    ("view", ToolName::View, "View a file, rendering markdown"),
    ("diff", ToolName::Diff, "Show the git diff of a file"),
];

pub(super) fn is_tool_command(name: &str) -> bool {
    name == "open" || name == "tool-state" || TOOL_COMMANDS.iter().any(|(tool, ..)| *tool == name)
}

/// Every subcommand of this module, for the root command and its help.
pub(super) fn commands() -> Vec<Command> {
    let mut commands: Vec<Command> = TOOL_COMMANDS
        .iter()
        .map(|(name, tool, about)| tool_command(name, *tool, about))
        .collect();
    commands.push(open_command());
    commands.push(tool_state_command());
    commands
}

fn path_arg(name: &'static str, required: bool) -> Arg {
    Arg::new("path")
        .value_name(name)
        .required(required)
        .value_hint(clap::ValueHint::AnyPath)
}

fn tool_command(name: &'static str, tool: ToolName, about: &'static str) -> Command {
    let command = Command::new(name)
        .about(about)
        .long_about(format!(
            "{about}.\n\nWithout --new-pane the tool takes over the current terminal until it quits. \
With --new-pane (inside Liska, or with a Liska server running) it opens in a new pane."
        ))
        .arg(
            Arg::new("new-pane")
                .long("new-pane")
                .action(ArgAction::SetTrue)
                .help("Open the tool in a new Liska pane"),
        )
        .arg(
            Arg::new("direction")
                .long("direction")
                .value_name("right|down")
                .value_parser(["right", "down"])
                .help("Where the new pane goes (implies --new-pane; default: right)"),
        )
        .arg(
            Arg::new("from-pane")
                .long("from-pane")
                .value_name("ID")
                .help("Pane to split (implies --new-pane; default: this pane, else the focused one)"),
        );
    match tool {
        ToolName::Files | ToolName::Git => command.arg(
            path_arg("PATH", false).help("Folder to open (default: the pane's current folder)"),
        ),
        ToolName::Edit => command
            .arg(
                Arg::new("line")
                    .long("line")
                    .value_name("N")
                    .value_parser(clap::value_parser!(u32))
                    .help("Put the cursor on this line"),
            )
            .arg(path_arg("FILE", true)),
        ToolName::View => command.arg(path_arg("FILE", true)),
        ToolName::Diff => command
            .arg(
                Arg::new("staged")
                    .long("staged")
                    .action(ArgAction::SetTrue)
                    .help("Show the staged diff"),
            )
            .arg(path_arg("PATH", true)),
    }
}

fn open_command() -> Command {
    Command::new("open")
        .about("Open a file next to a tool pane (used by the tools)")
        .long_about(
            "Open a file from a tool pane, following Liska's placement rules: the first open \
splits to the right of the calling pane, later opens reuse the pane it opened, and a pane with \
unsaved changes is never replaced.\n\n--kind edit uses the editor rule: `[tools] editor` in the \
config file, then $VISUAL, then $EDITOR, then the built-in editor. $VISUAL and $EDITOR are read \
from the environment of the Liska server, not of the calling pane.",
        )
        .arg(
            Arg::new("from-pane")
                .long("from-pane")
                .value_name("ID")
                .required(true)
                .help("The pane that asks; it must exist"),
        )
        .arg(
            Arg::new("kind")
                .long("kind")
                .value_name("edit|preview|diff")
                .value_parser(["edit", "preview", "diff"])
                .default_value("edit"),
        )
        .arg(
            Arg::new("line")
                .long("line")
                .value_name("N")
                .value_parser(clap::value_parser!(u32)),
        )
        .arg(Arg::new("staged").long("staged").action(ArgAction::SetTrue))
        .arg(path_arg("PATH", true))
}

fn tool_state_command() -> Command {
    Command::new("tool-state")
        .about("Report a tool pane's unsaved-changes state (used by the tools)")
        .arg(
            Arg::new("pane")
                .long("pane")
                .value_name("ID")
                .required(true),
        )
        .arg(
            Arg::new("dirty")
                .long("dirty")
                .value_name("true|false")
                .value_parser(clap::value_parser!(bool))
                .required(true),
        )
}

/// What a parsed command line asks for.
#[derive(Debug, PartialEq)]
enum Plan {
    /// Replace this process with `liska-tools <args>`.
    Exec(Vec<String>),
    /// Ask the server for a new pane; run `liska-tools <fallback>` here when
    /// no server is running.
    NewPane {
        request: Request,
        fallback: Vec<String>,
    },
    /// Send one request and print the response.
    Request(Request),
}

fn absolute(matches: &ArgMatches, cwd: &Path) -> Option<PathBuf> {
    matches
        .try_get_one::<String>("path")
        .ok()
        .flatten()
        .filter(|path| !path.is_empty())
        .map(|path| crate::tools::absolute_path(Path::new(path), cwd))
}

fn plan(
    name: &str,
    args: &[String],
    env_pane_id: Option<String>,
    cwd: &Path,
) -> Result<Plan, clap::Error> {
    let command = commands()
        .into_iter()
        .find(|command| command.get_name() == name)
        .expect("tool command name checked by the caller")
        .bin_name(format!("liska {name}"));
    let matches = command
        .try_get_matches_from(std::iter::once(name.to_string()).chain(args.iter().cloned()))?;
    let path = absolute(&matches, cwd);
    let path_text = || {
        path.as_ref()
            .map(|path| path.to_string_lossy().into_owned())
    };

    if name == "tool-state" {
        return Ok(Plan::Request(Request {
            id: "cli:tool:state".into(),
            method: Method::ToolState(ToolStateParams {
                pane_id: matches
                    .get_one::<String>("pane")
                    .cloned()
                    .unwrap_or_default(),
                dirty: matches.get_one::<bool>("dirty").copied().unwrap_or(false),
            }),
        }));
    }
    if name == "open" {
        let kind = match matches.get_one::<String>("kind").map(String::as_str) {
            Some("preview") => ToolOpenKind::Preview,
            Some("diff") => ToolOpenKind::Diff,
            _ => ToolOpenKind::Edit,
        };
        return Ok(Plan::Request(Request {
            id: "cli:tool:open".into(),
            method: Method::ToolOpen(ToolOpenParams {
                from_pane_id: matches
                    .get_one::<String>("from-pane")
                    .cloned()
                    .unwrap_or_default(),
                kind,
                line: matches.get_one::<u32>("line").copied(),
                staged: matches.get_flag("staged"),
                path: path_text().unwrap_or_default(),
            }),
        }));
    }

    let (_, tool, _) = TOOL_COMMANDS
        .iter()
        .find(|(tool, ..)| *tool == name)
        .expect("tool command name checked by the caller");
    let line = matches.try_get_one::<u32>("line").ok().flatten().copied();
    let staged = matches
        .try_get_one::<bool>("staged")
        .ok()
        .flatten()
        .copied()
        .unwrap_or(false);
    let exec_args = BuiltinTool {
        kind: match tool {
            ToolName::Files => ToolKind::Files,
            ToolName::Git => ToolKind::Git,
            ToolName::Edit => ToolKind::Edit,
            ToolName::View => ToolKind::View,
            ToolName::Diff => ToolKind::Diff,
        },
        path: path.clone(),
        line,
        staged,
    }
    .args();

    let direction = matches.get_one::<String>("direction").map(String::as_str);
    let from_pane = matches.get_one::<String>("from-pane").cloned();
    if !(matches.get_flag("new-pane") || direction.is_some() || from_pane.is_some()) {
        return Ok(Plan::Exec(exec_args));
    }
    Ok(Plan::NewPane {
        request: Request {
            id: "cli:tool:start".into(),
            method: Method::ToolStart(ToolStartParams {
                tool: *tool,
                path: path_text(),
                from_pane_id: from_pane.or(env_pane_id.filter(|pane| !pane.is_empty())),
                direction: if direction == Some("down") {
                    SplitDirection::Down
                } else {
                    SplitDirection::Right
                },
                line,
                staged,
                focus: true,
            }),
        },
        fallback: exec_args,
    })
}

pub(super) fn run_tool_command(name: &str, args: &[String]) -> std::io::Result<i32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let env_pane_id = std::env::var(crate::integration::LISKA_PANE_ID_ENV_VAR).ok();
    match plan(name, args, env_pane_id, &cwd) {
        Err(error) => super::print_clap_error(&error),
        Ok(Plan::Exec(tool_args)) => exec_tools(&tool_args),
        Ok(Plan::Request(request)) => super::print_response(&super::send_request(&request)?),
        Ok(Plan::NewPane { request, fallback }) => {
            let client = ApiClient::local();
            match client.request_value(&request) {
                Ok(response) => super::print_response(&response),
                // No server to ask: run the tool in this terminal instead.
                Err(ApiClientError::Io(err)) if super::server_not_running_error(&err) => {
                    exec_tools(&fallback)
                }
                Err(ApiClientError::Io(err)) => Err(err),
                Err(err) => Err(std::io::Error::other(err)),
            }
        }
    }
}

/// Replaces this process with `liska-tools` (Unix) or runs it and waits
/// (Windows, which has no exec). Returns only on failure or, on Windows, with
/// the tool's exit code.
fn exec_tools(tool_args: &[String]) -> std::io::Result<i32> {
    let config = crate::config::Config::load().config;
    let binary = match crate::tools::resolve_tools_binary(&config.tools.path) {
        Ok(binary) => binary,
        Err(message) => {
            eprintln!("liska: {message}");
            return Ok(1);
        }
    };
    let mut command = std::process::Command::new(&binary);
    command.args(tool_args);
    // Outside Liska no pane environment exists; the tools still take their
    // colours from Liska's config file.
    if std::env::var_os(crate::config::CONFIG_PATH_ENV_VAR).is_none() {
        command.env(
            crate::config::CONFIG_PATH_ENV_VAR,
            crate::tools::absolute_config_path(),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = command.exec();
        eprintln!("liska: could not start {}: {err}", binary.display());
        Ok(126)
    }
    #[cfg(not(unix))]
    {
        match command.status() {
            Ok(status) => Ok(status.code().unwrap_or(1)),
            Err(err) => {
                eprintln!("liska: could not start {}: {err}", binary.display());
                Ok(126)
            }
        }
    }
}

// The expected paths are written as Unix paths.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn run(name: &str, args: &[&str], pane: Option<&str>) -> Result<Plan, clap::Error> {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        plan(
            name,
            &args,
            pane.map(str::to_string),
            Path::new("/work/dir"),
        )
    }

    fn request_json(plan: Plan) -> serde_json::Value {
        match plan {
            Plan::Request(request) | Plan::NewPane { request, .. } => {
                serde_json::to_value(request).unwrap()
            }
            Plan::Exec(args) => panic!("expected a request, got exec {args:?}"),
        }
    }

    #[test]
    fn commands_are_well_formed_and_named() {
        for command in commands() {
            assert!(is_tool_command(command.get_name()));
            command.debug_assert();
        }
        assert!(!is_tool_command("pane"));
    }

    #[test]
    fn plain_tool_commands_exec_in_the_current_terminal_even_inside_a_pane() {
        assert_eq!(
            run("files", &[], Some("w1-1")).unwrap(),
            Plan::Exec(vec!["files".into()])
        );
        assert_eq!(
            run("git", &["sub"], None).unwrap(),
            Plan::Exec(vec!["git".into(), "--".into(), "/work/dir/sub".into()])
        );
        assert_eq!(
            run("edit", &["--line", "7", "/etc/hosts"], None).unwrap(),
            Plan::Exec(vec![
                "edit".into(),
                "--line".into(),
                "7".into(),
                "--".into(),
                "/etc/hosts".into()
            ])
        );
        assert_eq!(
            run("diff", &["--staged", "a.rs"], None).unwrap(),
            Plan::Exec(vec![
                "diff".into(),
                "--staged".into(),
                "--".into(),
                "/work/dir/a.rs".into()
            ])
        );
        assert_eq!(
            run("view", &["README.md"], None).unwrap(),
            Plan::Exec(vec![
                "view".into(),
                "--".into(),
                "/work/dir/README.md".into()
            ])
        );
    }

    #[test]
    fn a_path_starting_with_a_dash_is_made_absolute_not_an_option() {
        assert_eq!(
            run("view", &["--", "-rf"], None).unwrap(),
            Plan::Exec(vec!["view".into(), "--".into(), "/work/dir/-rf".into()])
        );
        // Without `--` clap refuses it instead of guessing.
        assert_eq!(run("view", &["-rf"], None).unwrap_err().exit_code(), 2);
    }

    #[test]
    fn new_pane_sends_tool_start_and_keeps_an_exec_fallback() {
        let Plan::NewPane { request, fallback } =
            run("files", &["--new-pane"], Some("w1-2")).unwrap()
        else {
            panic!("expected new pane");
        };
        assert_eq!(fallback, ["files"]);
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({"id":"cli:tool:start","method":"tool.start","params":{
                "tool":"files","from_pane_id":"w1-2","direction":"right","focus":true}})
        );

        assert_eq!(
            request_json(
                run(
                    "edit",
                    &[
                        "--direction",
                        "down",
                        "--from-pane",
                        "w1-9",
                        "--line",
                        "3",
                        "x.rs"
                    ],
                    Some("w1-2")
                )
                .unwrap()
            ),
            serde_json::json!({"id":"cli:tool:start","method":"tool.start","params":{
                "tool":"edit","path":"/work/dir/x.rs","from_pane_id":"w1-9",
                "direction":"down","line":3,"focus":true}})
        );
        // Outside Liska the server picks the focused pane.
        assert_eq!(
            request_json(run("git", &["--new-pane"], None).unwrap())["params"],
            serde_json::json!({"tool":"git","direction":"right","focus":true})
        );
    }

    #[test]
    fn open_and_tool_state_build_the_contract_requests() {
        assert_eq!(
            request_json(run("open", &["--from-pane", "w1-1", "src/a.rs"], None).unwrap()),
            serde_json::json!({"id":"cli:tool:open","method":"tool.open","params":{
                "from_pane_id":"w1-1","kind":"edit","path":"/work/dir/src/a.rs"}})
        );
        assert_eq!(
            request_json(
                run(
                    "open",
                    &[
                        "--from-pane",
                        "w1-1",
                        "--kind",
                        "diff",
                        "--staged",
                        "/r/a.rs"
                    ],
                    None
                )
                .unwrap()
            )["params"],
            serde_json::json!({"from_pane_id":"w1-1","kind":"diff","staged":true,"path":"/r/a.rs"})
        );
        assert_eq!(
            request_json(
                run(
                    "open",
                    &[
                        "--from-pane",
                        "w1-1",
                        "--kind",
                        "preview",
                        "--line",
                        "4",
                        "/r/a.md"
                    ],
                    None
                )
                .unwrap()
            )["params"],
            serde_json::json!({"from_pane_id":"w1-1","kind":"preview","line":4,"path":"/r/a.md"})
        );
        assert_eq!(
            request_json(run("tool-state", &["--pane", "w1-3", "--dirty", "true"], None).unwrap()),
            serde_json::json!({"id":"cli:tool:state","method":"tool.state","params":{
                "pane_id":"w1-3","dirty":true}})
        );
    }

    #[test]
    fn invalid_command_lines_are_rejected_before_any_request() {
        for (name, args) in [
            ("edit", vec![]),
            ("view", vec![]),
            ("diff", vec!["--staged"]),
            ("files", vec!["a", "b"]),
            ("files", vec!["--direction", "left"]),
            ("edit", vec!["--line", "x", "f"]),
            ("view", vec!["--line", "3", "f"]),
            ("open", vec!["/a"]),
            ("open", vec!["--from-pane", "p"]),
            ("open", vec!["--from-pane", "p", "--kind", "exec", "/a"]),
            ("tool-state", vec!["--pane", "p"]),
            ("tool-state", vec!["--pane", "p", "--dirty", "maybe"]),
            ("tool-state", vec!["--dirty", "true"]),
        ] {
            let err = run(name, &args, None).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{name} {args:?}");
        }
    }
}
