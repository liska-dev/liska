//! `liska ssh-session`: what runs in a pane opened on a server (SPEC 6.1).
//!
//! It runs the user's `ssh` and stays when the connection fails or drops
//! (`ssh` ends with 255): it says so and connects again on enter, never by
//! itself. Any other end of `ssh` (the user left with `exit`) ends the pane.
//! After a restart it waits for enter before the first connection, so several
//! panes do not ask for passwords at once.
//!
//! It tells Liska whether it is connected with a private OSC sequence, so the
//! panel can show a pane that waits.

use std::io::{BufRead, Write};

/// Hidden subcommand; not in the help.
pub(crate) const COMMAND: &str = "ssh-session";

/// What `ssh` returns when the connection failed or was lost.
const CONNECTION_LOST: i32 = 255;

/// The OSC that says whether the pane is connected: `7502;ssh=connected` or
/// `7502;ssh=waiting`.
pub(crate) const OSC: &[u8] = b"7502";

/// On Windows the console reads escape sequences only when asked to, and ssh
/// may have changed its mode before it ended.
#[cfg(windows)]
fn read_escape_sequences() {
    use windows_sys::Win32::System::Console::{
        GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        STD_OUTPUT_HANDLE,
    };
    // SAFETY: the standard output handle of this process, and a mode read
    // from it just before.
    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(handle, &mut mode) != 0 {
            SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }
}

#[cfg(not(windows))]
fn read_escape_sequences() {}

/// The message says ctrl+c closes the pane. On Windows a process started with
/// ctrl+c switched off passes that on to its children, so switch it back on.
#[cfg(windows)]
fn let_ctrl_c_close() {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: no handler; only the switch of this process.
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

#[cfg(not(windows))]
fn let_ctrl_c_close() {}

/// The keyboard mode of the console, put back after ssh, which changes it, so
/// that enter reaches [`wait_for_enter`] as a line.
#[cfg(windows)]
struct KeyboardMode(Option<u32>);

#[cfg(windows)]
impl KeyboardMode {
    fn save() -> Self {
        use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE};
        let mut mode = 0;
        // SAFETY: the standard input handle of this process.
        let saved = unsafe { GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut mode) } != 0;
        Self(saved.then_some(mode))
    }

    fn restore(&self) {
        use windows_sys::Win32::System::Console::{GetStdHandle, SetConsoleMode, STD_INPUT_HANDLE};
        if let Some(mode) = self.0 {
            // SAFETY: the standard input handle, and a mode it had before.
            unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), mode) };
        }
    }
}

/// Elsewhere ssh puts the terminal back itself when it ends.
#[cfg(not(windows))]
struct KeyboardMode;

#[cfg(not(windows))]
impl KeyboardMode {
    fn save() -> Self {
        Self
    }

    fn restore(&self) {}
}

fn report(connected: bool) {
    read_escape_sequences();
    let state = if connected { "connected" } else { "waiting" };
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]7502;ssh={state}\x07");
    let _ = out.flush();
}

/// Waits for enter. `false` when the input ended, so the pane can close.
fn wait_for_enter(message: &str) -> bool {
    report(false);
    let mut out = std::io::stdout();
    let _ = write!(out, "\r\n{message}\r\n");
    let _ = out.flush();
    let mut line = String::new();
    matches!(std::io::stdin().lock().read_line(&mut line), Ok(read) if read > 0)
}

struct Args<'a> {
    host: &'a str,
    wait_first: bool,
    command: &'a [String],
}

fn parse(args: &[String]) -> Option<Args<'_>> {
    let mut host = None;
    let mut wait_first = false;
    let mut rest = args.iter().enumerate();
    while let Some((index, arg)) = rest.next() {
        match arg.as_str() {
            "--host" => host = rest.next().map(|(_, host)| host.as_str()),
            "--wait" => wait_first = true,
            "--" => {
                let command = &args[index + 1..];
                return (!command.is_empty()).then_some(Args {
                    host: host?,
                    wait_first,
                    command,
                });
            }
            _ => return None,
        }
    }
    None
}

/// `liska ssh-session --host HOST [--wait] -- PROGRAM ARGS...`
pub(crate) fn run(args: &[String]) -> i32 {
    let Some(Args {
        host,
        mut wait_first,
        command,
    }) = parse(args)
    else {
        eprintln!("usage: liska {COMMAND} --host HOST [--wait] -- PROGRAM ARGS...");
        return 2;
    };
    let_ctrl_c_close();
    let keyboard = KeyboardMode::save();
    loop {
        if wait_first
            && !wait_for_enter(&format!(
                "{host}: press enter to connect, or ctrl+c to close this pane."
            ))
        {
            return 0;
        }
        report(true);
        let status = std::process::Command::new(&command[0])
            .args(&command[1..])
            .status();
        keyboard.restore();
        match status.map(|status| status.code()) {
            Ok(Some(CONNECTION_LOST)) => {}
            Ok(Some(code)) => return code,
            // Ended by a signal: the pane is closing.
            Ok(None) => return 1,
            Err(error) => {
                eprintln!("{}: {error}", command[0]);
            }
        }
        if !wait_for_enter(&format!(
            "Connection to {host} closed. Press enter to connect again, or ctrl+c to close this pane."
        )) {
            return 0;
        }
        wait_first = false;
    }
}

/// The `liska` program that runs [`run`], when this process is one. Panes on
/// a server run their `ssh` through it; elsewhere, as in tests, they run `ssh`
/// themselves.
pub(crate) fn helper_program() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let stem = exe.file_stem()?.to_str()?;
    (stem == "liska").then_some(exe)
}

/// The command line of a pane on `host` that runs `command` through the
/// helper; `wait_first` after a restart.
pub(crate) fn helper_argv(
    helper: &std::path::Path,
    host: &str,
    wait_first: bool,
    command: &[String],
) -> Vec<String> {
    let mut argv = vec![
        helper.display().to_string(),
        COMMAND.to_string(),
        "--host".to_string(),
        host.to_string(),
    ];
    if wait_first {
        argv.push("--wait".to_string());
    }
    argv.push("--".to_string());
    argv.extend(command.iter().cloned());
    argv
}

/// What an OSC 7502 body says: connected or not.
pub(crate) fn parse_report(payload: &[u8]) -> Option<bool> {
    match payload {
        b"ssh=connected" => Some(true),
        b"ssh=waiting" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_command_line_names_the_host_the_wait_and_the_program() {
        let args = strings("--host web1 --wait -- ssh -p 2222 web1");
        let parsed = parse(&args).unwrap();
        assert_eq!(parsed.host, "web1");
        assert!(parsed.wait_first);
        assert_eq!(parsed.command, strings("ssh -p 2222 web1"));
        assert!(
            !parse(&strings("--host web1 -- ssh web1"))
                .unwrap()
                .wait_first
        );
        for bad in [
            "--host web1",
            "-- ssh web1",
            "--host web1 --",
            "--what -- ssh",
        ] {
            assert!(parse(&strings(bad)).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_helper_is_given_its_own_command_line_back() {
        let argv = helper_argv(
            std::path::Path::new("/usr/bin/liska"),
            "db",
            true,
            &strings("ssh db"),
        );
        assert_eq!(
            argv,
            strings("/usr/bin/liska ssh-session --host db --wait -- ssh db")
        );
        let args = &argv[2..];
        let parsed = parse(args).unwrap();
        assert_eq!((parsed.host, parsed.wait_first), ("db", true));
    }

    #[test]
    fn only_liska_itself_runs_the_helper() {
        // A test program is no `liska`: panes there run ssh themselves.
        assert_eq!(helper_program(), None);
    }

    /// Run inside a real console pane by `pane::tests::the_ssh_helper_report_passes_the_windows_console`.
    #[test]
    #[ignore = "run inside a pane by a Windows test"]
    fn report_waiting_inside_a_pane() {
        report(false);
        std::thread::sleep(std::time::Duration::from_secs(10));
    }

    /// Run inside a real console pane by
    /// `pane::tests::the_ssh_helper_waits_and_connects_again_in_a_real_pane`: a
    /// server whose connection is lost at once.
    #[test]
    #[ignore = "run inside a pane by a pane test"]
    fn a_lost_connection_inside_a_pane() {
        let lost: &[&str] = if cfg!(windows) {
            &["cmd", "/d", "/c", "exit 255"]
        } else {
            &["sh", "-c", "exit 255"]
        };
        let mut args = strings("--host box --");
        args.extend(lost.iter().map(|word| word.to_string()));
        std::process::exit(run(&args));
    }

    #[test]
    fn the_osc_says_connected_or_waiting() {
        assert_eq!(parse_report(b"ssh=connected"), Some(true));
        assert_eq!(parse_report(b"ssh=waiting"), Some(false));
        assert_eq!(parse_report(b"ssh=other"), None);
    }
}
