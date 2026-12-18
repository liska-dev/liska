//! Finding the folder a WSL pane is in.
//!
//! Windows only sees `wsl.exe`, whose own folder is a Windows one, and most
//! Linux shells do not report theirs. So a WSL pane starts with a marker in
//! its environment that `wsl.exe` passes on into the distribution; the pane's
//! processes are found there by that marker, whatever shell it runs.

use std::io::Write as _;
use std::process::Stdio;
use std::time::Duration;

use portable_pty::CommandBuilder;

const MARKER: &str = "LISKA_WSL_PANE";
/// How long a caller waits for the distribution to answer (usually 0.2 s).
const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// Prints the folder of the process in the pane's foreground, or of its shell.
/// `$1` is the marker. `grep -z` reads the NUL-separated environments in one
/// process; after the command name, `stat` holds the state, parent, process
/// group, session, terminal and the terminal's foreground group.
const FIND_CWD: &str = r#"marker=$1 front= shell=
for file in $(grep -lzxF -- "LISKA_WSL_PANE=$marker" /proc/[0-9]*/environ 2>/dev/null); do
  pid=${file#/proc/}; pid=${pid%/environ}
  { read -r stat <"/proc/$pid/stat"; } 2>/dev/null || continue
  set -- ${stat##*) }
  cwd=$(readlink "/proc/$pid/cwd") || continue
  [ "$6" = "$pid" ] && front=$cwd
  [ "$4" = "$pid" ] && shell=$cwd
done
printf %s "${front:-$shell}"
"#;

/// Marks a pane command that starts WSL; leaves others alone.
pub(super) fn apply_marker(command: &mut CommandBuilder) {
    let argv: Vec<String> = command
        .get_argv()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if !crate::tools::wsl::is_wsl_command(&argv) {
        return;
    }
    command.env(MARKER, super::next_pane_runtime_marker());
    let passed = match command.get_env("WSLENV").and_then(|value| value.to_str()) {
        Some(existing) if !existing.is_empty() => format!("{existing}:{MARKER}/u"),
        _ => format!("{MARKER}/u"),
    };
    command.env("WSLENV", passed);
}

/// The Linux folder of the pane whose `wsl.exe` is `pid`, asked of `distro`.
pub(crate) fn wsl_pane_cwd(pid: u32, distro: &str) -> Option<String> {
    let marker = super::process_environment_variable(pid, MARKER)?;
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let wsl = std::path::Path::new(&system).join(r"System32\wsl.exe");
    let mut child = crate::noninteractive_process::command(wsl)
        .args(["-d", distro, "--exec", "sh", "-s", "--", &marker])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // The script goes through stdin: no quoting rules of wsl.exe to satisfy.
    child.stdin.take()?.write_all(FIND_CWD.as_bytes()).ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = std::io::Read::read_to_string(&mut stdout, &mut text);
        let _ = sender.send(read.ok().map(|_| text));
    });
    let text = answer.recv_timeout(ANSWER_TIMEOUT);
    if text.is_err() {
        tracing::warn!(
            distro,
            "the WSL distribution did not say which folder the pane is in"
        );
        let _ = child.kill();
    }
    let _ = child.wait();
    text.ok().flatten().filter(|cwd| cwd.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wsl_commands_are_marked_and_wslenv_is_kept() {
        let mut wsl = CommandBuilder::new(r"C:\Windows\System32\wsl.exe");
        wsl.args(["-d", "Ubuntu"]);
        wsl.env("WSLENV", "EDITOR/u");
        apply_marker(&mut wsl);
        assert!(wsl.get_env(MARKER).is_some_and(|value| !value.is_empty()));
        assert_eq!(
            wsl.get_env("WSLENV").and_then(|value| value.to_str()),
            Some("EDITOR/u:LISKA_WSL_PANE/u")
        );

        let mut cmd = CommandBuilder::new("cmd.exe");
        apply_marker(&mut cmd);
        assert!(cmd.get_env(MARKER).is_none());
    }
}
