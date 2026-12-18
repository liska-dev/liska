//! `liska-tools`: Liska's tool panes in one executable.

use std::path::PathBuf;
use std::process::ExitCode;

use liska_tools::diff::{DiffOptions, DiffTool};
use liska_tools::edit::{EditOptions, EditTool};
use liska_tools::files::FilesTool;
use liska_tools::git::GitTool;
use liska_tools::host::{self, HostOptions};
use liska_tools::view::{ViewOptions, ViewTool};

const USAGE: &str = "\
liska-tools: Liska tool panes

Usage:
  liska-tools view [--readonly-hint] <file>   Markdown and file viewer
  liska-tools edit [--line N] <file>          File editor
  liska-tools diff [--staged] <file>          Read-only diff of one file
  liska-tools files [path]                    File manager
  liska-tools git [path]                      Git status

Options:
  --theme <name>   Colour theme (also read from LISKA_THEME)
  -h, --help       Show this help
  -V, --version    Show the version
";

/// Exit status for a command line that cannot be carried out as written.
const EXIT_USAGE: u8 = 2;

struct Args {
    command: String,
    paths: Vec<PathBuf>,
    readonly_hint: bool,
    staged: bool,
    line: Option<usize>,
    theme: Option<String>,
}

fn parse(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut parsed = Args {
        command: String::new(),
        paths: Vec::new(),
        readonly_hint: false,
        staged: false,
        line: None,
        theme: std::env::var("LISKA_THEME").ok().filter(|t| !t.is_empty()),
    };
    let mut args = args.peekable();
    let mut only_paths = false;
    while let Some(arg) = args.next() {
        let text = arg.to_str();
        match text {
            Some("--") if !only_paths => only_paths = true,
            Some("--readonly-hint") if !only_paths => parsed.readonly_hint = true,
            Some("--staged") if !only_paths => parsed.staged = true,
            Some("--line") if !only_paths => {
                let n = args.next().ok_or("--line needs a number")?;
                let n = n
                    .to_string_lossy()
                    .parse()
                    .map_err(|_| "--line needs a number")?;
                parsed.line = Some(n);
            }
            Some("--theme") if !only_paths => {
                let name = args.next().ok_or("--theme needs a name")?;
                parsed.theme = Some(name.to_string_lossy().into_owned());
            }
            Some(flag) if !only_paths && flag.starts_with('-') && flag.len() > 1 => {
                return Err(format!("unknown option: {flag}"));
            }
            Some(word) if parsed.command.is_empty() && !only_paths => {
                parsed.command = word.to_string();
            }
            _ => parsed.paths.push(PathBuf::from(arg)),
        }
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    if raw.is_empty() || raw.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return if raw.is_empty() {
            ExitCode::from(EXIT_USAGE)
        } else {
            ExitCode::SUCCESS
        };
    }
    if raw.iter().any(|a| a == "-V" || a == "--version") {
        println!("liska-tools {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let args = match parse(raw.into_iter()) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("liska-tools: {e}\n\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let options = HostOptions { theme: args.theme };
    let result = match args.command.as_str() {
        "view" => {
            let [path] = args.paths.as_slice() else {
                eprintln!("liska-tools: view takes exactly one file\n\n{USAGE}");
                return ExitCode::from(EXIT_USAGE);
            };
            let view = ViewOptions {
                readonly_hint: args.readonly_hint,
            };
            ViewTool::open(path, view).and_then(|tool| host::run(tool, &options))
        }
        "git" => {
            let path = match args.paths.as_slice() {
                [] => PathBuf::from("."),
                [path] => path.clone(),
                _ => {
                    eprintln!("liska-tools: git takes at most one path\n\n{USAGE}");
                    return ExitCode::from(EXIT_USAGE);
                }
            };
            GitTool::open(&path).and_then(|tool| host::run(tool, &options))
        }
        "diff" => {
            let [path] = args.paths.as_slice() else {
                eprintln!("liska-tools: diff takes exactly one file\n\n{USAGE}");
                return ExitCode::from(EXIT_USAGE);
            };
            let diff = DiffOptions {
                staged: args.staged,
            };
            DiffTool::open(path, diff).and_then(|tool| host::run(tool, &options))
        }
        "files" => {
            if args.paths.len() > 1 {
                eprintln!("liska-tools: files takes at most one folder\n\n{USAGE}");
                return ExitCode::from(EXIT_USAGE);
            }
            let start = args.paths.first().map(PathBuf::as_path);
            FilesTool::open(start).and_then(|tool| host::run(tool, &options))
        }
        "edit" => {
            let [path] = args.paths.as_slice() else {
                eprintln!("liska-tools: edit takes exactly one file\n\n{USAGE}");
                return ExitCode::from(EXIT_USAGE);
            };
            let edit = EditOptions { line: args.line };
            EditTool::open(path, edit).and_then(|tool| host::run(tool, &options))
        }
        other => {
            eprintln!("liska-tools: unknown command: {other}\n\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    match result {
        // Outside Liska an "open" replaces this tool (CORE_CONTRACT.md);
        // this returns only when there is nothing to become.
        Ok(()) => match liska_tools::core_link::exec_pending() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("liska-tools: {e}");
                ExitCode::FAILURE
            }
        },
        Err(e) => {
            eprintln!("liska-tools: {e:#}");
            ExitCode::FAILURE
        }
    }
}
