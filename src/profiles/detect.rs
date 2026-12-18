//! Profile detection (SPEC 6.1).
//!
//! The rules are pure functions over their inputs (folder lists, command
//! output, registry values and an "is this a file" probe) so the Windows rules
//! are unit-tested on Linux with fixture data. The only OS-specific code is
//! the small input-gathering wrapper at the bottom of this file.

// The Windows rules are only reached from Windows builds and from tests.
#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use super::{program_name, ShellProfile};

/// Suffix that marks a detected WSL profile, e.g. "Ubuntu (WSL)".
pub(crate) const WSL_SUFFIX: &str = " (WSL)";

/// Distros that back container tools and are not meant to be used as shells.
const INTERNAL_WSL_DISTRO_PREFIXES: &[&str] =
    &["docker-desktop", "rancher-desktop", "podman-machine"];

/// `/etc/shells` entries that are not interactive shells worth a profile.
/// `sh` is listed because SPEC 6.1 leaves out plain `sh`; `tmux` and `screen`
/// are multiplexers that some distributions register as login shells.
#[cfg(any(unix, test))]
const SKIPPED_UNIX_SHELLS: &[&str] = &[
    "sh",
    "nologin",
    "false",
    "true",
    "git-shell",
    "tmux",
    "screen",
];

// ---------------------------------------------------------------------------
// Linux and macOS
// ---------------------------------------------------------------------------

/// The login shell first, then the other `/etc/shells` entries. An entry is
/// dropped when it is missing, is not an interactive shell, or is the same
/// program as an earlier entry: same canonical path (`/bin/bash` and
/// `/usr/bin/bash`) or same file name.
#[cfg(any(unix, test))]
pub(crate) fn detect_unix(
    login_shell: Option<&str>,
    etc_shells: &str,
    is_file: &dyn Fn(&str) -> bool,
    canonicalize: &dyn Fn(&str) -> Option<String>,
) -> Vec<ShellProfile> {
    let listed = etc_shells
        .lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| line.starts_with('/'));
    let candidates = login_shell
        .map(str::trim)
        .filter(|shell| shell.starts_with('/'))
        .into_iter()
        .chain(listed);

    let mut profiles: Vec<ShellProfile> = Vec::new();
    let mut seen_canonical: Vec<String> = Vec::new();
    for candidate in candidates {
        let name = program_name(candidate);
        if name.is_empty() || SKIPPED_UNIX_SHELLS.contains(&name.as_str()) {
            continue;
        }
        if !is_file(candidate) {
            continue;
        }
        let canonical = canonicalize(candidate).unwrap_or_else(|| candidate.to_string());
        // A canonical target with a skipped name is the same program under an
        // alias (for example a restricted-shell link); keep going by name.
        if seen_canonical.contains(&canonical)
            || profiles.iter().any(|profile| profile.name == name)
        {
            continue;
        }
        seen_canonical.push(canonical);
        profiles.push(ShellProfile::new(name, candidate));
    }
    profiles
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// Everything Windows detection looks at, gathered by the caller.
#[derive(Debug, Clone, Default)]
pub(crate) struct WindowsInputs {
    /// `PATH` folders, in order.
    pub(crate) path_dirs: Vec<String>,
    /// `%SystemRoot%`, e.g. `C:\Windows`.
    pub(crate) system_root: Option<String>,
    /// `%ProgramFiles%`, `%ProgramW6432%` and `%ProgramFiles(x86)%`.
    pub(crate) program_files: Vec<String>,
    /// `%LOCALAPPDATA%`.
    pub(crate) local_app_data: Option<String>,
    /// Output of `reg query HKLM\SOFTWARE\GitForWindows /v InstallPath`
    /// (and the HKCU equivalent), concatenated.
    pub(crate) git_registry_output: String,
    /// Output of
    /// `reg query HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss /s /v DistributionName`.
    pub(crate) lxss_registry_output: String,
    /// Raw bytes printed by `wsl.exe -l -q` when it ran successfully.
    pub(crate) wsl_list_output: Option<Vec<u8>>,
}

fn win_join(dir: &str, rest: &str) -> String {
    format!("{}\\{}", dir.trim_end_matches(['\\', '/']), rest)
}

fn first_file(
    candidates: impl IntoIterator<Item = String>,
    is_file: &dyn Fn(&str) -> bool,
) -> Option<String> {
    candidates.into_iter().find(|candidate| is_file(candidate))
}

fn on_path(inputs: &WindowsInputs, file: &str) -> Vec<String> {
    inputs
        .path_dirs
        .iter()
        .filter(|dir| !dir.trim().is_empty())
        .map(|dir| win_join(dir, file))
        .collect()
}

/// PowerShell 7, Windows PowerShell, cmd, Git Bash, then one profile per WSL
/// distro.
pub(crate) fn detect_windows(
    inputs: &WindowsInputs,
    is_file: &dyn Fn(&str) -> bool,
) -> Vec<ShellProfile> {
    let mut profiles = Vec::new();

    let pwsh = on_path(inputs, "pwsh.exe")
        .into_iter()
        .chain(
            inputs
                .program_files
                .iter()
                .map(|dir| win_join(dir, "PowerShell\\7\\pwsh.exe")),
        )
        .chain(
            inputs
                .local_app_data
                .iter()
                .map(|dir| win_join(dir, "Microsoft\\WindowsApps\\pwsh.exe")),
        );
    if let Some(command) = first_file(pwsh, is_file) {
        profiles.push(ShellProfile::new("PowerShell 7", command));
    }

    let powershell = inputs
        .system_root
        .iter()
        .map(|root| win_join(root, "System32\\WindowsPowerShell\\v1.0\\powershell.exe"))
        .chain(on_path(inputs, "powershell.exe"));
    if let Some(command) = first_file(powershell, is_file) {
        profiles.push(ShellProfile::new("Windows PowerShell", command));
    }

    let cmd = inputs
        .system_root
        .iter()
        .map(|root| win_join(root, "System32\\cmd.exe"))
        .chain(on_path(inputs, "cmd.exe"));
    if let Some(command) = first_file(cmd, is_file) {
        profiles.push(ShellProfile::new("Command Prompt", command));
    }

    if let Some(command) = first_file(git_bash_candidates(inputs), is_file) {
        // `-i -l` is what Git for Windows' own "Git Bash" shortcut uses.
        profiles.push(ShellProfile::new("Git Bash", command).with_args(["-i", "-l"]));
    }

    let distros = wsl_distros(inputs);
    if !distros.is_empty() {
        let wsl = inputs
            .system_root
            .iter()
            .map(|root| win_join(root, "System32\\wsl.exe"))
            .chain(on_path(inputs, "wsl.exe"));
        let command = first_file(wsl, is_file).unwrap_or_else(|| "wsl.exe".to_string());
        for distro in distros {
            profiles.push(
                ShellProfile::new(format!("{distro}{WSL_SUFFIX}"), command.clone())
                    // `--cd ~` starts in the distro's home folder instead of
                    // the Windows folder the pane was opened from.
                    .with_args(["-d", distro.as_str(), "--cd", "~"]),
            );
        }
    }

    profiles
}

/// Git Bash locations: the installer's registry value, the usual install
/// folders, then next to a `git.exe` found on `PATH`. A bare `bash.exe` on
/// `PATH` is deliberately not used: `System32\bash.exe` is the WSL launcher.
fn git_bash_candidates(inputs: &WindowsInputs) -> Vec<String> {
    let mut roots = parse_reg_values(&inputs.git_registry_output, "InstallPath");
    roots.extend(inputs.program_files.iter().map(|dir| win_join(dir, "Git")));
    roots.extend(
        inputs
            .local_app_data
            .iter()
            .map(|dir| win_join(dir, "Programs\\Git")),
    );
    for dir in &inputs.path_dirs {
        let trimmed = dir.trim().trim_end_matches(['\\', '/']);
        let lower = trimmed.to_ascii_lowercase().replace('/', "\\");
        for suffix in ["\\cmd", "\\bin", "\\mingw64\\bin", "\\usr\\bin"] {
            if lower.ends_with(&format!("\\git{suffix}")) {
                roots.push(trimmed[..trimmed.len() - suffix.len()].to_string());
            }
        }
    }
    let mut candidates: Vec<String> = Vec::new();
    for root in roots {
        let candidate = win_join(&root, "bin\\bash.exe");
        if !candidates
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&candidate))
        {
            candidates.push(candidate);
        }
    }
    candidates
}

/// Values of `name` in `reg.exe query` output. Lines look like
/// `    InstallPath    REG_SZ    C:\Program Files\Git`.
pub(crate) fn parse_reg_values(output: &str, name: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix(name)?;
            if !rest.starts_with(char::is_whitespace) {
                return None;
            }
            let rest = rest.trim_start();
            let rest = rest
                .strip_prefix("REG_SZ")
                .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))?;
            let value = rest.trim();
            (!value.is_empty()).then(|| value.to_string())
        })
        .collect()
}

/// Decodes `wsl.exe -l -q` output. It is UTF-16LE (with or without a byte
/// order mark) on every released WSL; UTF-8 is accepted too because
/// `WSL_UTF8=1` switches the encoding.
pub(crate) fn decode_wsl_list(bytes: &[u8]) -> Vec<String> {
    let text = if looks_like_utf16le(bytes) {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.lines()
        .map(|line| {
            line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0')
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

fn looks_like_utf16le(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xff, 0xfe]) {
        return true;
    }
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) || bytes.len() < 2 {
        return false;
    }
    // ASCII text in UTF-16LE has a zero in every second byte.
    let pairs = bytes.len() / 2;
    let zero_high = bytes.chunks_exact(2).filter(|pair| pair[1] == 0).count();
    zero_high * 2 > pairs
}

/// A distro name `wsl.exe` accepts: letters, digits, `.`, `_` and `-`.
/// Anything else is a message (for example "WSL is not installed"), not a name.
fn is_wsl_distro_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn is_internal_wsl_distro(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    INTERNAL_WSL_DISTRO_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Installed distros worth a profile: from `wsl.exe -l -q` when it ran, plus
/// any the registry lists, in that order and without duplicates.
pub(crate) fn wsl_distros(inputs: &WindowsInputs) -> Vec<String> {
    let listed = inputs
        .wsl_list_output
        .as_deref()
        .map(decode_wsl_list)
        .unwrap_or_default();
    let registered = parse_reg_values(&inputs.lxss_registry_output, "DistributionName");
    let mut distros: Vec<String> = Vec::new();
    for name in listed.into_iter().chain(registered) {
        if !is_wsl_distro_name(&name) || is_internal_wsl_distro(&name) {
            continue;
        }
        if distros
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        distros.push(name);
    }
    distros
}

// ---------------------------------------------------------------------------
// Matching for the add-only redetect
// ---------------------------------------------------------------------------

/// Identity of a profile's program for `liska profiles detect`: the command
/// path, compared case-insensitively with either slash on Windows and by
/// canonical path elsewhere. WSL profiles all share `wsl.exe`, so for them the
/// distro named by `-d`/`--distribution` is part of the identity.
pub(crate) fn command_identity(
    profile: &ShellProfile,
    target_windows: bool,
    canonicalize: &dyn Fn(&str) -> Option<String>,
) -> (String, Option<String>) {
    let command = profile.command.trim();
    let path = if target_windows {
        command.replace('/', "\\").to_ascii_lowercase()
    } else {
        canonicalize(command).unwrap_or_else(|| command.to_string())
    };
    let distro = (program_name(command) == "wsl")
        .then(|| {
            profile
                .args
                .iter()
                .position(|arg| arg == "-d" || arg == "--distribution")
                .and_then(|index| profile.args.get(index + 1))
                .map(|distro| distro.to_ascii_lowercase())
        })
        .flatten();
    (path, distro)
}

/// The detected profiles that `existing` does not have yet, matched by
/// [`command_identity`]. Existing profiles are never changed or removed. A
/// new profile whose name is already taken gets a numbered name.
pub(crate) fn missing_profiles(
    existing: &[ShellProfile],
    detected: Vec<ShellProfile>,
    target_windows: bool,
    canonicalize: &dyn Fn(&str) -> Option<String>,
) -> Vec<ShellProfile> {
    let mut known: Vec<(String, Option<String>)> = existing
        .iter()
        .map(|profile| command_identity(profile, target_windows, canonicalize))
        .collect();
    let mut names: Vec<String> = existing
        .iter()
        .map(|profile| profile.name.clone())
        .collect();
    let mut missing = Vec::new();
    for mut profile in detected {
        let identity = command_identity(&profile, target_windows, canonicalize);
        if known.contains(&identity) {
            continue;
        }
        if names.contains(&profile.name) {
            let base = profile.name.clone();
            let mut number = 2;
            while names.contains(&format!("{base} ({number})")) {
                number += 1;
            }
            profile.name = format!("{base} ({number})");
        }
        known.push(identity);
        names.push(profile.name.clone());
        missing.push(profile);
    }
    missing
}

// ---------------------------------------------------------------------------
// This machine
// ---------------------------------------------------------------------------

/// Runs detection for the machine this process runs on.
#[cfg(not(windows))]
pub(crate) fn detect_system() -> Vec<ShellProfile> {
    let login_shell = std::env::var("SHELL").ok();
    let etc_shells = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    detect_unix(
        login_shell.as_deref(),
        &etc_shells,
        &|path| super::is_launchable_file(std::path::Path::new(path)),
        &super::real_canonicalize,
    )
}

/// Runs detection for the machine this process runs on.
///
/// NOT COMPILED ON LINUX: this function and `run_for_output` below are the
/// only Windows-only lines of profile detection. They only gather inputs with
/// `std` (environment variables, `reg.exe` and `wsl.exe` output); every rule
/// is in the pure functions above.
#[cfg(windows)]
pub(crate) fn detect_system() -> Vec<ShellProfile> {
    let env = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
    let mut program_files = Vec::new();
    for key in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Some(dir) = env(key) {
            if !program_files.contains(&dir) {
                program_files.push(dir);
            }
        }
    }
    let path_dirs = std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .filter_map(|dir| dir.into_os_string().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    let reg = |args: &[&str]| {
        run_for_output("reg.exe", args)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    };
    let git_registry_output = format!(
        "{}\n{}",
        reg(&[
            "query",
            "HKLM\\SOFTWARE\\GitForWindows",
            "/v",
            "InstallPath"
        ]),
        reg(&[
            "query",
            "HKCU\\SOFTWARE\\GitForWindows",
            "/v",
            "InstallPath"
        ]),
    );
    let lxss_registry_output = reg(&[
        "query",
        "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss",
        "/s",
        "/v",
        "DistributionName",
    ]);
    // The registry answers without starting the WSL service. `wsl.exe` is
    // only asked when the registry lists nothing.
    let wsl_list_output = if parse_reg_values(&lxss_registry_output, "DistributionName").is_empty()
    {
        run_for_output("wsl.exe", &["-l", "-q"])
    } else {
        None
    };
    let inputs = WindowsInputs {
        path_dirs,
        system_root: env("SystemRoot"),
        program_files,
        local_app_data: env("LOCALAPPDATA"),
        git_registry_output,
        lxss_registry_output,
        wsl_list_output,
    };
    detect_windows(&inputs, &|path| {
        super::is_launchable_file(std::path::Path::new(path))
    })
}

/// Standard output of a helper program, or `None` when
/// it could not be started or reported failure.
#[cfg(windows)]
fn run_for_output(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let output = crate::noninteractive_process::command(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}
