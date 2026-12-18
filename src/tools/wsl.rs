//! SPEC 6.4: a tool opened from a pane that runs a WSL distro works on the
//! Windows side against `\\wsl$\<distro>\...`.
//!
//! The translation is a pure function so it can be tested on any system. It
//! is only called on Windows (see `tool_path_for_pane`), and that Windows call
//! site has never been compiled or run.

/// The distro a pane command starts, when the command is `wsl` / `wsl.exe`
/// with `-d <name>`, `--distribution <name>` or `--distribution=<name>`.
///
/// A `wsl.exe` command without a distro runs the user's default distro, whose
/// name is not known here; `default_distro` supplies it when the caller knows.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn wsl_distro(command: &[String], default_distro: Option<&str>) -> Option<String> {
    let (program, args) = command.split_first()?;
    let name = program
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(program)
        .to_ascii_lowercase();
    if name != "wsl" && name != "wsl.exe" {
        return None;
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let distro = match arg.as_str() {
            "-d" | "--distribution" => args.next().map(String::as_str),
            // Everything after these is the command run inside the distro.
            "--" | "-e" | "--exec" => break,
            other => other.strip_prefix("--distribution="),
        };
        if let Some(distro) = distro {
            return valid_distro(distro);
        }
    }
    default_distro.and_then(valid_distro)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn valid_distro(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'));
    ok.then(|| name.to_string())
}

/// Translates a Linux path inside the distro started by `command` to the path
/// Windows programs use for it.
///
/// - `/home/me/src` in distro `Ubuntu` becomes `\\wsl$\Ubuntu\home\me\src`.
/// - `/mnt/c/Users/me` is a Windows drive mounted in the distro and becomes
///   `C:\Users\me`.
///
/// Returns `None` when the pane does not run WSL, the distro is unknown, or
/// the path is not an absolute Linux path free of `.`/`..` and backslashes.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn wsl_unc_path(
    command: &[String],
    default_distro: Option<&str>,
    linux_path: &str,
) -> Option<String> {
    let distro = wsl_distro(command, default_distro)?;
    if !linux_path.starts_with('/') || linux_path.contains(['\\', '\0']) {
        return None;
    }
    let parts: Vec<&str> = linux_path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if parts.iter().any(|part| *part == "." || *part == "..") {
        return None;
    }
    if let ["mnt", drive, rest @ ..] = parts.as_slice() {
        let mut letters = drive.chars();
        if let (Some(letter), None) = (letters.next(), letters.next()) {
            if letter.is_ascii_alphabetic() {
                let mut out = format!("{}:\\", letter.to_ascii_uppercase());
                out.push_str(&rest.join("\\"));
                return Some(out);
            }
        }
    }
    let mut out = format!("\\\\wsl$\\{distro}");
    if parts.is_empty() {
        out.push('\\');
    }
    for part in parts {
        out.push('\\');
        out.push_str(part);
    }
    Some(out)
}

/// The folder a tool should be opened on for a pane with the given launch
/// command and current folder. Identity everywhere except Windows panes that
/// run WSL, where the Linux folder is mapped to its `\\wsl$` path.
pub(crate) fn tool_path_for_pane(
    pane_command: Option<&[String]>,
    cwd: std::path::PathBuf,
) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        if let Some(translated) = pane_command.and_then(|command| {
            // OSC 7 reports from the distro carry forward slashes; a cwd that
            // Windows itself resolved does not start with one.
            let linux = cwd.to_str()?.replace('\\', "/");
            wsl_unc_path(command, None, &linux)
        }) {
            return std::path::PathBuf::from(translated);
        }
    }
    #[cfg(not(windows))]
    let _ = pane_command;
    cwd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn distro_is_read_from_the_wsl_command_line() {
        assert_eq!(
            wsl_distro(&cmd(&["wsl.exe", "-d", "Ubuntu-24.04"]), None).as_deref(),
            Some("Ubuntu-24.04")
        );
        assert_eq!(
            wsl_distro(
                &cmd(&[r"C:\Windows\System32\WSL.EXE", "--distribution=Debian"]),
                None
            )
            .as_deref(),
            Some("Debian")
        );
        assert_eq!(
            wsl_distro(&cmd(&["wsl", "--cd", "~", "--distribution", "Arch"]), None).as_deref(),
            Some("Arch")
        );
        assert_eq!(wsl_distro(&cmd(&["wsl.exe"]), None), None);
        assert_eq!(
            wsl_distro(&cmd(&["wsl.exe"]), Some("Ubuntu")).as_deref(),
            Some("Ubuntu")
        );
        // `-d` after `--` belongs to the Linux command, not to wsl.exe.
        assert_eq!(
            wsl_distro(&cmd(&["wsl", "--", "ls", "-d", "x"]), None),
            None
        );
        assert_eq!(wsl_distro(&cmd(&["pwsh.exe", "-d", "Ubuntu"]), None), None);
        assert_eq!(wsl_distro(&cmd(&["wsl", "-d", r"..\evil"]), None), None);
        assert_eq!(wsl_distro(&[], None), None);
    }

    #[test]
    fn linux_paths_become_wsl_unc_paths() {
        let ubuntu = cmd(&["wsl.exe", "-d", "Ubuntu"]);
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/home/me/src").as_deref(),
            Some(r"\\wsl$\Ubuntu\home\me\src")
        );
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/home//me/").as_deref(),
            Some(r"\\wsl$\Ubuntu\home\me")
        );
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/").as_deref(),
            Some(r"\\wsl$\Ubuntu\")
        );
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/home/me/my project").as_deref(),
            Some(r"\\wsl$\Ubuntu\home\me\my project")
        );
    }

    #[test]
    fn mounted_windows_drives_become_drive_paths() {
        let ubuntu = cmd(&["wsl.exe", "-d", "Ubuntu"]);
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/mnt/c/Users/me").as_deref(),
            Some(r"C:\Users\me")
        );
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/mnt/d").as_deref(),
            Some(r"D:\")
        );
        // Not a drive letter: an ordinary Linux folder.
        assert_eq!(
            wsl_unc_path(&ubuntu, None, "/mnt/data/x").as_deref(),
            Some(r"\\wsl$\Ubuntu\mnt\data\x")
        );
    }

    #[test]
    fn unusable_inputs_are_rejected() {
        let ubuntu = cmd(&["wsl.exe", "-d", "Ubuntu"]);
        assert_eq!(wsl_unc_path(&ubuntu, None, "relative/path"), None);
        assert_eq!(wsl_unc_path(&ubuntu, None, "/home/../etc"), None);
        assert_eq!(wsl_unc_path(&ubuntu, None, r"/home\me"), None);
        assert_eq!(wsl_unc_path(&ubuntu, None, r"C:\Users\me"), None);
        assert_eq!(wsl_unc_path(&cmd(&["bash"]), None, "/home/me"), None);
        assert_eq!(wsl_unc_path(&cmd(&["wsl.exe"]), None, "/home/me"), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn tool_path_is_unchanged_off_windows() {
        let ubuntu = cmd(&["wsl.exe", "-d", "Ubuntu"]);
        assert_eq!(
            tool_path_for_pane(Some(&ubuntu), "/home/me".into()),
            std::path::PathBuf::from("/home/me")
        );
    }
}
