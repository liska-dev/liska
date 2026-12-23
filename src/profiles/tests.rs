use std::collections::BTreeMap;
use std::path::Path;

use super::config_edit::{
    add_profiles, existing_profiles, first_run_detection_at, needs_first_run_detection,
    redetect_at, render_profile,
};
use super::detect::{
    command_identity, decode_wsl_list, detect_unix, detect_windows, missing_profiles,
    parse_reg_values, wsl_distros, WindowsInputs,
};
use super::*;

fn no_canonical(_: &str) -> Option<String> {
    None
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "liska-profiles-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn names(profiles: &[ShellProfile]) -> Vec<&str> {
    profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect()
}

// --- Linux / macOS detection ------------------------------------------------

const ETC_SHELLS: &str = "# /etc/shells: valid login shells\n/bin/sh\n/usr/bin/sh\n/bin/bash\n/usr/bin/bash\n/bin/rbash\n/usr/bin/rbash\n/bin/dash\n/usr/bin/dash\n/usr/bin/tmux\n/usr/bin/screen\n/bin/zsh\n/usr/bin/zsh\n/usr/sbin/nologin\n/bin/false\n/usr/bin/fish # friendly\n/usr/bin/git-shell\n/opt/gone/elvish\n";

fn fixture_is_file(path: &str) -> bool {
    !path.starts_with("/opt/gone")
}

/// Merged-/usr layout: `/bin` is a link to `/usr/bin`, `rbash` links to `bash`.
fn fixture_canonical(path: &str) -> Option<String> {
    let path = path
        .replace("/usr/bin/", "/bin/")
        .replace("/bin/", "/usr/bin/");
    Some(path.replace("rbash", "bash"))
}

#[test]
fn unix_detection_puts_the_login_shell_first_and_drops_duplicates_and_non_shells() {
    let profiles = detect_unix(
        Some("/usr/bin/zsh"),
        ETC_SHELLS,
        &fixture_is_file,
        &fixture_canonical,
    );
    assert_eq!(names(&profiles), ["zsh", "bash", "dash", "fish"]);
    assert_eq!(profiles[0].command, "/usr/bin/zsh");
    // The first listed spelling of a duplicate is the one kept.
    assert_eq!(profiles[1].command, "/bin/bash");
    assert!(profiles.iter().all(|profile| profile.args.is_empty()));
}

#[test]
fn unix_detection_dedupes_by_file_name_when_paths_do_not_resolve() {
    let profiles = detect_unix(
        None,
        "/bin/bash\n/usr/local/bin/bash\n/bin/sh\n/sbin/nologin\n",
        &|_| true,
        &no_canonical,
    );
    assert_eq!(names(&profiles), ["bash"]);
    assert_eq!(profiles[0].command, "/bin/bash");
}

#[test]
fn unix_detection_skips_a_login_shell_that_is_plain_sh_or_missing() {
    let profiles = detect_unix(Some("/bin/sh"), "/bin/bash\n", &|_| true, &no_canonical);
    assert_eq!(names(&profiles), ["bash"]);
    let profiles = detect_unix(
        Some("/opt/gone/zsh"),
        "/bin/bash\n",
        &fixture_is_file,
        &no_canonical,
    );
    assert_eq!(names(&profiles), ["bash"]);
    assert!(detect_unix(None, "", &|_| true, &no_canonical).is_empty());
}

#[cfg(unix)]
#[test]
fn unix_detection_on_this_machine_finds_real_launchable_shells() {
    let profiles = super::detect::detect_system();
    for profile in &profiles {
        assert!(profile.is_available(), "{profile:?}");
        assert!(
            !["sh", "nologin", "false"].contains(&program_name(&profile.command).as_str()),
            "{profile:?}"
        );
    }
    let mut unique = names(&profiles);
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), profiles.len());
    // Any machine that runs the test suite has bash or another shell in /etc/shells.
    if std::fs::read_to_string("/etc/shells").is_ok_and(|shells| shells.contains("/bash")) {
        assert!(names(&profiles).contains(&"bash"), "{profiles:?}");
    }
}

// --- Windows detection (fixture data) ---------------------------------------

fn utf16le(text: &str, bom: bool) -> Vec<u8> {
    let mut bytes = if bom { vec![0xff, 0xfe] } else { Vec::new() };
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

fn windows_inputs() -> WindowsInputs {
    WindowsInputs {
        path_dirs: vec![
            r"C:\Windows\system32".into(),
            r"C:\Windows".into(),
            r"C:\Program Files\PowerShell\7\".into(),
            r"C:\Program Files\Git\cmd".into(),
        ],
        system_root: Some(r"C:\Windows".into()),
        program_files: vec![r"C:\Program Files".into(), r"C:\Program Files (x86)".into()],
        local_app_data: Some(r"C:\Users\me\AppData\Local".into()),
        git_registry_output: String::new(),
        lxss_registry_output: String::new(),
        wsl_list_output: Some(utf16le(
            "Ubuntu\r\ndocker-desktop\r\nDebian\r\ndocker-desktop-data\r\n",
            false,
        )),
    }
}

fn windows_files(path: &str) -> bool {
    [
        r"C:\Program Files\PowerShell\7\pwsh.exe",
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\System32\wsl.exe",
        // The WSL launcher must never be mistaken for Git Bash.
        r"C:\Windows\system32\bash.exe",
        r"C:\Program Files\Git\bin\bash.exe",
    ]
    .contains(&path)
}

#[test]
fn windows_detection_finds_every_shell_and_one_profile_per_wsl_distro() {
    let profiles = detect_windows(&windows_inputs(), &windows_files);
    assert_eq!(
        names(&profiles),
        [
            "PowerShell 7",
            "Windows PowerShell",
            "Command Prompt",
            "Git Bash",
            "Ubuntu (WSL)",
            "Debian (WSL)",
        ]
    );
    assert_eq!(
        profiles[0].command,
        r"C:\Program Files\PowerShell\7\pwsh.exe"
    );
    assert!(profiles[0].args.is_empty());
    assert_eq!(
        profiles[1].command,
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
    );
    assert_eq!(profiles[2].command, r"C:\Windows\System32\cmd.exe");
    assert_eq!(profiles[3].command, r"C:\Program Files\Git\bin\bash.exe");
    assert_eq!(profiles[3].args, ["-i", "-l"]);
    // A WSL profile starts in the distro's home folder.
    assert_eq!(profiles[4].command, r"C:\Windows\System32\wsl.exe");
    assert_eq!(profiles[4].args, ["-d", "Ubuntu", "--cd", "~"]);
    assert_eq!(profiles[5].args, ["-d", "Debian", "--cd", "~"]);
}

#[test]
fn windows_detection_reports_only_what_is_installed() {
    let inputs = WindowsInputs {
        path_dirs: vec![r"C:\Windows\system32".into()],
        system_root: Some(r"C:\Windows".into()),
        wsl_list_output: None,
        ..WindowsInputs::default()
    };
    let profiles = detect_windows(&inputs, &|path| {
        path == r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
            || path == r"C:\Windows\System32\cmd.exe"
            || path == r"C:\Windows\system32\bash.exe"
    });
    assert_eq!(names(&profiles), ["Windows PowerShell", "Command Prompt"]);
}

#[test]
fn windows_detection_finds_git_bash_through_the_registry_and_user_installs() {
    let registry = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\GitForWindows\r\n    InstallPath    REG_SZ    D:\\Tools\\Git\r\n\r\n";
    assert_eq!(parse_reg_values(registry, "InstallPath"), [r"D:\Tools\Git"]);
    let inputs = WindowsInputs {
        git_registry_output: registry.into(),
        ..WindowsInputs::default()
    };
    let profiles = detect_windows(&inputs, &|path| path == r"D:\Tools\Git\bin\bash.exe");
    assert_eq!(names(&profiles), ["Git Bash"]);
    assert_eq!(profiles[0].command, r"D:\Tools\Git\bin\bash.exe");

    let inputs = WindowsInputs {
        local_app_data: Some(r"C:\Users\me\AppData\Local".into()),
        ..WindowsInputs::default()
    };
    let user_install = r"C:\Users\me\AppData\Local\Programs\Git\bin\bash.exe";
    let profiles = detect_windows(&inputs, &|path| path == user_install);
    assert_eq!(profiles[0].command, user_install);

    // Found next to a git.exe on PATH, whatever the folder's letter case.
    let inputs = WindowsInputs {
        path_dirs: vec![r"E:\Apps\GIT\cmd\".into()],
        ..WindowsInputs::default()
    };
    let profiles = detect_windows(&inputs, &|path| path == r"E:\Apps\GIT\bin\bash.exe");
    assert_eq!(profiles[0].command, r"E:\Apps\GIT\bin\bash.exe");
}

#[test]
fn wsl_list_output_is_decoded_from_utf16le_with_and_without_a_bom() {
    let expected = ["Ubuntu-22.04", "docker-desktop", "Debian"];
    let text = "Ubuntu-22.04\r\ndocker-desktop\r\n\r\nDebian\r\n";
    assert_eq!(decode_wsl_list(&utf16le(text, false)), expected);
    assert_eq!(decode_wsl_list(&utf16le(text, true)), expected);
    // WSL_UTF8=1 makes wsl.exe print UTF-8.
    assert_eq!(decode_wsl_list(text.as_bytes()), expected);
    assert!(decode_wsl_list(&[]).is_empty());
    // A trailing odd byte or stray NULs do not produce phantom entries.
    let mut odd = utf16le("Ubuntu\r\n\0\r\n", false);
    odd.push(0x41);
    assert_eq!(decode_wsl_list(&odd), ["Ubuntu"]);
}

#[test]
fn wsl_distros_skip_docker_internals_messages_and_duplicates() {
    let lxss = "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{a}\r\n    DistributionName    REG_SZ    Ubuntu\r\n\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{b}\r\n    DistributionName    REG_SZ    docker-desktop-data\r\n\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{c}\r\n    DistributionName    REG_SZ    Arch\r\n";
    let inputs = WindowsInputs {
        lxss_registry_output: lxss.into(),
        wsl_list_output: Some(utf16le(
            "ubuntu\r\nDocker-Desktop\r\nrancher-desktop\r\npodman-machine-default\r\n",
            true,
        )),
        ..WindowsInputs::default()
    };
    assert_eq!(wsl_distros(&inputs), ["ubuntu", "Arch"]);

    // "WSL is not installed" help text is not a list of distros.
    let inputs = WindowsInputs {
        wsl_list_output: Some(utf16le(
            "Windows Subsystem for Linux has no installed distributions.\r\nUse 'wsl.exe --list --online' to list available distributions\r\n",
            false,
        )),
        ..WindowsInputs::default()
    };
    assert!(wsl_distros(&inputs).is_empty());
    assert!(detect_windows(&inputs, &|_| false).is_empty());

    // The registry alone is enough, and wsl.exe falls back to PATH lookup.
    let inputs = WindowsInputs {
        lxss_registry_output: lxss.into(),
        ..WindowsInputs::default()
    };
    let profiles = detect_windows(&inputs, &|_| false);
    assert_eq!(names(&profiles), ["Ubuntu (WSL)", "Arch (WSL)"]);
    assert_eq!(profiles[0].command, "wsl.exe");
}

// --- Add-only redetect ------------------------------------------------------

#[test]
fn redetect_only_adds_profiles_missing_by_command_path() {
    let existing = vec![
        // Renamed and given arguments by the user: still the same program.
        ShellProfile::new("My PowerShell", r"c:/program files/powershell/7/PWSH.EXE")
            .with_args(["-NoLogo"]),
        ShellProfile::new("Ubuntu (WSL)", r"C:\Windows\System32\wsl.exe")
            .with_args(["-d", "Ubuntu", "--cd", "/srv"]),
        // Same name as a detected profile, different program.
        ShellProfile::new("Git Bash", r"D:\Other\bash.exe"),
    ];
    let detected = detect_windows(&windows_inputs(), &windows_files);
    let missing = missing_profiles(&existing, detected.clone(), true, &no_canonical);
    assert_eq!(
        names(&missing),
        [
            "Windows PowerShell",
            "Command Prompt",
            "Git Bash (2)",
            "Debian (WSL)"
        ]
    );
    // Running it again with the result merged adds nothing.
    let merged: Vec<ShellProfile> = existing.iter().cloned().chain(missing).collect();
    assert!(missing_profiles(&merged, detected, true, &no_canonical).is_empty());
}

#[test]
fn command_identity_compares_canonical_paths_on_unix() {
    let bin = ShellProfile::new("bash", "/bin/bash");
    let usr = ShellProfile::new("bash again", "/usr/bin/bash");
    assert_eq!(
        command_identity(&bin, false, &fixture_canonical),
        command_identity(&usr, false, &fixture_canonical)
    );
    assert_ne!(
        command_identity(&bin, false, &no_canonical),
        command_identity(&usr, false, &no_canonical)
    );
    assert!(missing_profiles(&[bin], vec![usr], false, &fixture_canonical).is_empty());
}

#[test]
fn redetect_file_keeps_existing_profiles_comments_and_other_keys() {
    let dir = temp_dir("redetect");
    let path = dir.join("config.toml");
    let original = "# my config\nonboarding = false\n\n[terminal]\n# keep this comment\nshell_mode = \"login\"   # trailing note\n\n[[profiles]]\nname = \"work\"            # hand written\ncommand = \"/bin/bash\"\nargs = [\"--rcfile\", \"/work/rc\"]\n\n[ui]\nmouse_scroll_lines = 5\n";
    std::fs::write(&path, original).unwrap();
    let detected = vec![
        ShellProfile::new("bash", "/usr/bin/bash"),
        ShellProfile::new("fish", "/usr/bin/fish"),
    ];

    let added = redetect_at(&path, detected.clone(), false, &fixture_canonical).unwrap();
    assert_eq!(names(&added), ["fish"]);

    let written = std::fs::read_to_string(&path).unwrap();
    // Everything the user wrote is still there, byte for byte, in order.
    let mut rest = written.as_str();
    for line in original.lines() {
        let at = rest
            .find(line)
            .unwrap_or_else(|| panic!("lost {line:?} in:\n{written}"));
        rest = &rest[at + line.len()..];
    }
    let config: toml::Value = written.parse().unwrap();
    let profiles = existing_profiles(&config);
    assert_eq!(names(&profiles), ["work", "fish"]);
    assert_eq!(profiles[0].args, ["--rcfile", "/work/rc"]);
    assert_eq!(config["ui"]["mouse_scroll_lines"].as_integer(), Some(5));
    assert_eq!(config["terminal"]["shell_mode"].as_str(), Some("login"));
    assert_eq!(config["profiles_detected"].as_bool(), Some(true));

    // A second run changes nothing.
    let added = redetect_at(&path, detected, false, &fixture_canonical).unwrap();
    assert!(added.is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn redetect_refuses_to_touch_an_invalid_config_file() {
    let dir = temp_dir("invalid");
    let path = dir.join("config.toml");
    std::fs::write(&path, "[terminal\nbroken").unwrap();
    let err = redetect_at(
        &path,
        vec![ShellProfile::new("bash", "/bin/bash")],
        false,
        &no_canonical,
    )
    .unwrap_err();
    assert!(err.contains("not valid TOML"), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[terminal\nbroken");

    // `profiles` written as a plain value cannot take appended tables.
    std::fs::write(&path, "profiles = []\n").unwrap();
    assert!(redetect_at(
        &path,
        vec![ShellProfile::new("bash", "/bin/bash")],
        false,
        &no_canonical
    )
    .is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "profiles = []\n");
    let _ = std::fs::remove_dir_all(dir);
}

// --- First-start detection ---------------------------------------------------

#[test]
fn first_start_detection_runs_once_and_never_again() {
    let dir = temp_dir("first-run");
    let path = dir.join("nested").join("config.toml");
    let detect = || vec![ShellProfile::new("zsh", "/usr/bin/zsh")];

    // No config file yet: detection runs and creates it.
    assert_eq!(first_run_detection_at(&path, detect), Ok(true));
    let written = std::fs::read_to_string(&path).unwrap();
    let config: toml::Value = written.parse().unwrap();
    assert_eq!(names(&existing_profiles(&config)), ["zsh"]);
    assert_eq!(config["profiles_detected"].as_bool(), Some(true));

    // Already detected: nothing happens, the detector is not even called.
    assert_eq!(
        first_run_detection_at(&path, || panic!("must not detect twice")),
        Ok(false)
    );

    // The user deletes every profile: the marker keeps detection off.
    std::fs::write(&path, "profiles_detected = true\n[ui]\n").unwrap();
    assert_eq!(
        first_run_detection_at(&path, || panic!("must not re-detect")),
        Ok(false)
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "profiles_detected = true\n[ui]\n"
    );

    // Hand-written profiles without a marker are left alone too.
    std::fs::write(&path, "[[profiles]]\nname = \"x\"\ncommand = \"/bin/x\"\n").unwrap();
    assert_eq!(
        first_run_detection_at(&path, || panic!("config already has profiles")),
        Ok(false)
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn first_start_detection_records_the_marker_even_when_nothing_is_found() {
    let dir = temp_dir("first-run-empty");
    let path = dir.join("config.toml");
    std::fs::write(&path, "# comment\n[ui]\nmouse_scroll_lines = 3\n").unwrap();
    assert_eq!(first_run_detection_at(&path, Vec::new), Ok(true));
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("# comment"));
    assert!(!needs_first_run_detection(&written));
    assert!(!needs_first_run_detection("[terminal\nbroken"));
    assert!(needs_first_run_detection(""));
    let _ = std::fs::remove_dir_all(dir);
}

// --- Config round trip --------------------------------------------------------

#[test]
fn rendered_profiles_round_trip_through_the_config_loader() {
    let mut env = BTreeMap::new();
    env.insert("EDITOR".to_string(), "nvim".to_string());
    env.insert("odd key".to_string(), "va\"lue".to_string());
    let profiles = vec![
        ShellProfile::new("PowerShell 7", r"C:\Program Files\PowerShell\7\pwsh.exe"),
        ShellProfile {
            name: "Ubuntu \"LTS\" (WSL)".into(),
            command: r"C:\Windows\System32\wsl.exe".into(),
            args: vec!["-d".into(), "Ubuntu".into(), "--cd".into(), "~".into()],
            cwd: Some("~/src".into()),
            env,
            ssh_host: None,
        },
    ];
    let text = add_profiles("default_profile = \"PowerShell 7\"\n", &profiles).unwrap();
    assert!(text.contains(&render_profile(&profiles[0])));

    let config: crate::config::Config = toml::from_str(&text).unwrap();
    assert_eq!(config.profiles, profiles);
    assert_eq!(config.default_profile.as_deref(), Some("PowerShell 7"));
    assert_eq!(config.profiles_detected, Some(true));
}

#[test]
fn config_without_profiles_keeps_the_default_shell_fallback() {
    let config: crate::config::Config =
        toml::from_str("[terminal]\ndefault_shell = \"nu\"\n").unwrap();
    assert!(config.profiles.is_empty());
    assert_eq!(config.default_profile, None);
    assert_eq!(startup_default_profile(&config), None);
    assert_eq!(config.terminal.default_shell, "nu");
}

#[test]
fn invalid_profile_entries_are_dropped_without_failing_the_config() {
    let config: crate::config::Config = toml::from_str(
        "[[profiles]]\nname = \"ok\"\ncommand = \"/bin/bash\"\n\n[[profiles]]\nname = \"no command\"\n\n[[profiles]]\nname = \"\"\ncommand = \"/bin/zsh\"\n\n[[profiles]]\nname = \"ok\"\ncommand = \"/bin/duplicate-name\"\n\n[[profiles]]\nname = \"bad args\"\ncommand = \"x\"\nargs = \"not a list\"\n\n[terminal]\nshell_mode = \"login\"\n",
    )
    .unwrap();
    assert_eq!(names(&config.profiles), ["ok"]);
    assert_eq!(config.profiles[0].command, "/bin/bash");
    assert_eq!(
        config.terminal.shell_mode,
        crate::config::ShellModeConfig::Login
    );
}

// --- Default selection ----------------------------------------------------------

fn windows_profiles() -> Vec<ShellProfile> {
    detect_windows(&windows_inputs(), &windows_files)
}

#[test]
fn default_profile_prefers_the_configured_name() {
    let profiles = windows_profiles();
    let pick = |configured| {
        select_default_profile(&profiles, configured, true, None, &no_canonical)
            .map(|profile| profile.name.as_str())
    };
    assert_eq!(pick(Some("Git Bash")), Some("Git Bash"));
    assert_eq!(pick(Some("git bash")), Some("Git Bash"));
    // Unknown or blank names fall back to the platform rule.
    assert_eq!(pick(Some("gone")), Some("PowerShell 7"));
    assert_eq!(pick(Some("  ")), Some("PowerShell 7"));
    assert_eq!(pick(None), Some("PowerShell 7"));
}

#[test]
fn default_profile_on_windows_is_powershell_7_then_windows_powershell() {
    let mut profiles = windows_profiles();
    let pick = |profiles: &[ShellProfile]| {
        select_default_profile(profiles, None, true, Some("/bin/bash"), &no_canonical)
            .map(|profile| profile.name.clone())
    };
    assert_eq!(pick(&profiles).as_deref(), Some("PowerShell 7"));
    profiles.retain(|profile| profile.name != "PowerShell 7");
    assert_eq!(pick(&profiles).as_deref(), Some("Windows PowerShell"));
    profiles.retain(|profile| profile.name != "Windows PowerShell");
    assert_eq!(pick(&profiles), None);
}

#[test]
fn default_profile_on_unix_is_the_login_shell() {
    let profiles = vec![
        ShellProfile::new("bash", "/bin/bash"),
        ShellProfile::new("zsh", "/usr/bin/zsh"),
        ShellProfile::new("fish", "/usr/bin/fish"),
    ];
    let pick = |login, canonicalize: &dyn Fn(&str) -> Option<String>| {
        select_default_profile(&profiles, None, false, login, canonicalize)
            .map(|profile| profile.name.as_str())
    };
    assert_eq!(pick(Some("/usr/bin/zsh"), &no_canonical), Some("zsh"));
    // Same program under /bin and /usr/bin.
    assert_eq!(
        pick(Some("/usr/bin/bash"), &fixture_canonical),
        Some("bash")
    );
    // A different file with the same name is not the login shell; the caller
    // then launches `$SHELL` itself.
    assert_eq!(pick(Some("/opt/homebrew/bin/fish"), &no_canonical), None);
    assert_eq!(pick(Some("/bin/ksh"), &no_canonical), None);
    assert_eq!(pick(None, &no_canonical), None);
}

#[test]
fn effective_default_keeps_an_explicit_default_shell_unless_default_profile_is_set() {
    let profiles = vec![ShellProfile::new("sh", "/bin/sh")];
    assert_eq!(effective_default_profile(&[], None, ""), None);
    assert_eq!(effective_default_profile(&profiles, None, "nu"), None);
    assert_eq!(
        effective_default_profile(&profiles, Some("sh"), "nu").map(|profile| profile.name),
        Some("sh".into())
    );
}

// --- Availability ------------------------------------------------------------------

#[cfg(unix)] // `PATH` is split the way the system running the test does it
#[test]
fn resolve_program_checks_paths_as_written_and_bare_names_on_path() {
    let files = ["/usr/bin/zsh", "/opt/tools/nu"];
    let is_file = |path: &Path| files.contains(&path.to_str().unwrap());
    let path = std::ffi::OsString::from("/usr/local/bin:/usr/bin:/opt/tools");
    let resolve = |command| resolve_program(command, Some(path.as_os_str()), false, &is_file);
    assert_eq!(resolve("/usr/bin/zsh"), Some("/usr/bin/zsh".into()));
    assert_eq!(resolve("zsh"), Some("/usr/bin/zsh".into()));
    assert_eq!(resolve("nu"), Some("/opt/tools/nu".into()));
    assert_eq!(resolve("/usr/bin/fish"), None);
    assert_eq!(resolve("fish"), None);
    assert_eq!(resolve("  "), None);
    assert_eq!(resolve_program("zsh", None, false, &is_file), None);
}

#[test]
fn resolve_program_tries_windows_extensions() {
    let is_file = |path: &Path| path.to_str() == Some(r"C:\Windows\System32\wsl.exe");
    assert!(resolve_program(r"C:\Windows\System32\wsl", None, true, &is_file).is_some());
    assert!(resolve_program(r"C:\Windows\System32\wsl.exe", None, true, &is_file).is_some());
    assert!(resolve_program(r"C:\Windows\System32\cmd.exe", None, true, &is_file).is_none());
}

#[cfg(unix)]
#[test]
fn missing_programs_are_reported_unavailable_and_keep_their_place() {
    let profiles = vec![
        ShellProfile::new("real", "/bin/sh"),
        ShellProfile::new("gone", "/definitely/not/here/zsh"),
        ShellProfile::new("gone-on-path", "liska-no-such-shell-program"),
    ];
    let statuses = profile_statuses(&profiles, Some("real"));
    assert_eq!(
        statuses
            .iter()
            .map(|status| (
                status.profile.name.as_str(),
                status.available,
                status.is_default
            ))
            .collect::<Vec<_>>(),
        [
            ("real", true, true),
            ("gone", false, false),
            ("gone-on-path", false, false)
        ]
    );
    assert_eq!(
        super::cli::format_list_line(&statuses[1]),
        "  gone\t/definitely/not/here/zsh\t(not found)"
    );
    assert_eq!(
        super::cli::format_list_line(&statuses[0]),
        "* real\t/bin/sh"
    );
}

#[test]
fn program_name_handles_both_path_styles() {
    assert_eq!(
        program_name(r"C:\Program Files\PowerShell\7\pwsh.exe"),
        "pwsh"
    );
    assert_eq!(program_name("/usr/bin/zsh"), "zsh");
    assert_eq!(program_name("WSL.EXE"), "wsl");
}

// --- Servers from the SSH config -----------------------------------------------

/// The user's SSH config for one test: a home folder of its own.
struct SshHome {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

fn ssh_home(name: &str, config: &str) -> SshHome {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let home = temp_dir(&format!("ssh-{name}"));
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::write(home.join(".ssh/config"), config).unwrap();
    let previous = ["HOME", "USERPROFILE"]
        .into_iter()
        .map(|key| (key, std::env::var_os(key)))
        .collect();
    std::env::set_var("HOME", &home);
    std::env::set_var("USERPROFILE", &home);
    SshHome {
        _lock: lock,
        previous,
    }
}

impl Drop for SshHome {
    fn drop(&mut self) {
        for (key, value) in &self.previous {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

fn state_with(profiles: Vec<ShellProfile>) -> crate::app::state::AppState {
    let mut state = crate::app::state::AppState::test_new();
    state.profiles = profiles;
    state
}

#[test]
fn servers_follow_the_shells_and_a_shell_of_the_same_name_wins() {
    let _home = ssh_home("list", "Host web1\nHost db\nHost *\n");
    let own = ShellProfile::new("db (ssh)", "/usr/local/bin/my-db-shell");
    let state = state_with(vec![ShellProfile::new("bash", "/bin/bash"), own.clone()]);
    let profiles = state.profiles_with_hosts();
    assert_eq!(names(&profiles), ["bash", "db (ssh)", "web1 (ssh)"]);
    assert_eq!(profiles[1], own, "the config file's own entry is kept");
    assert_eq!(profiles[2].ssh_host.as_deref(), Some("web1"));
}

#[test]
fn a_server_is_found_by_its_name_and_may_be_the_default() {
    let _home = ssh_home("find", "Host web1\nHost db\n");
    let mut state = state_with(vec![ShellProfile::new("sh", "/bin/sh")]);
    // A program that exists on every system: this test itself.
    state.ssh.program = std::env::current_exe().unwrap().display().to_string();
    let found = state
        .resolve_shell_profile(Some("db (ssh)"))
        .unwrap()
        .unwrap();
    assert_eq!(found.args, ["db"]);
    assert_eq!(found.ssh_host.as_deref(), Some("db"));
    assert!(matches!(
        state.resolve_shell_profile(Some("gone (ssh)")),
        Err(ProfileError::NotFound(_))
    ));
    state.default_profile = Some("web1 (ssh)".into());
    let default = state.default_shell_profile().unwrap();
    assert_eq!(default.ssh_host.as_deref(), Some("web1"));
}

#[test]
fn no_servers_when_they_are_switched_off() {
    let _home = ssh_home("off", "Host web1\n");
    let mut state = state_with(vec![ShellProfile::new("bash", "/bin/bash")]);
    state.ssh.hosts = false;
    assert_eq!(names(&state.profiles_with_hosts()), ["bash"]);
    assert!(matches!(
        state.resolve_shell_profile(Some("web1 (ssh)")),
        Err(ProfileError::NotFound(_))
    ));
}

#[test]
fn servers_are_never_written_to_the_config_file() {
    let rendered = render_profile(&crate::ssh_hosts::host_profile("web1", &Default::default()));
    assert!(!rendered.contains("ssh_host"), "{rendered}");
}
