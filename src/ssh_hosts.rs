//! Servers in the shell list: the `Host` names of the user's SSH config.
//!
//! The config is read each time the list is needed, so a host added or
//! removed there shows at once and nothing is copied into Liska's settings.
//! Liska reads only the names. Connecting, keys, the agent, jump hosts and
//! `known_hosts` all stay with the user's own `ssh` program.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::profiles::ShellProfile;

/// `Include` nesting `ssh` itself allows.
const MAX_INCLUDE_DEPTH: usize = 16;

/// The `[ssh]` section of the config file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct SshConfig {
    /// List the hosts of `~/.ssh/config` in the shell list.
    pub hosts: bool,
    /// The program that connects. Empty: `ssh`, found on `PATH`.
    pub program: String,
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            hosts: true,
            program: String::new(),
        }
    }
}

impl SshConfig {
    pub(crate) fn program(&self) -> &str {
        match self.program.trim() {
            "" => "ssh",
            program => program,
        }
    }
}

/// The hosts found, in the order of the config, and what could not be read.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct HostList {
    pub(crate) hosts: Vec<String>,
    pub(crate) problems: Vec<String>,
}

/// `~/.ssh/config`; on Windows `%USERPROFILE%\.ssh\config`, where Windows'
/// OpenSSH looks whatever `HOME` says.
pub(crate) fn user_config_path() -> Option<PathBuf> {
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    } else {
        std::env::var_os("HOME")
    };
    home.filter(|home| !home.is_empty())
        .map(|home| PathBuf::from(home).join(".ssh").join("config"))
}

/// The hosts of the user's SSH config. A missing config has none and is no
/// problem.
pub(crate) fn user_hosts() -> HostList {
    match user_config_path() {
        Some(path) => read_hosts(&path),
        None => HostList::default(),
    }
}

/// The hosts of the config at `path`, following `Include`.
pub(crate) fn read_hosts(path: &Path) -> HostList {
    let mut list = HostList::default();
    let ssh_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let home = ssh_dir.parent().map(Path::to_path_buf);
    match std::fs::read_to_string(path) {
        Ok(content) => read_content(&content, path, &ssh_dir, home.as_deref(), 0, &mut list),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => list
            .problems
            .push(format!("{}: cannot be read: {error}", path.display())),
    }
    list
}

fn read_content(
    content: &str,
    file: &Path,
    ssh_dir: &Path,
    home: Option<&Path>,
    depth: usize,
    list: &mut HostList,
) {
    for (number, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = || format!("{} line {}", file.display(), number + 1);
        let (keyword, rest) = split_keyword(line);
        let words = match split_words(rest) {
            Ok(words) => words,
            Err(problem) => {
                list.problems.push(format!("{}: {problem}", at()));
                continue;
            }
        };
        if keyword.eq_ignore_ascii_case("host") {
            if words.is_empty() {
                list.problems.push(format!("{}: Host without a name", at()));
            }
            for word in words {
                if is_single_host(&word) && !list.hosts.contains(&word) {
                    list.hosts.push(word);
                }
            }
        } else if keyword.eq_ignore_ascii_case("include") {
            if depth + 1 >= MAX_INCLUDE_DEPTH {
                list.problems.push(format!(
                    "{}: Include goes deeper than {MAX_INCLUDE_DEPTH}",
                    at()
                ));
                continue;
            }
            for word in words {
                match included_files(&word, ssh_dir, home) {
                    Ok(files) => {
                        for included in files {
                            match std::fs::read_to_string(&included) {
                                Ok(content) => read_content(
                                    &content,
                                    &included,
                                    ssh_dir,
                                    home,
                                    depth + 1,
                                    list,
                                ),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                                Err(error) => list.problems.push(format!(
                                    "{}: cannot be read: {error}",
                                    included.display()
                                )),
                            }
                        }
                    }
                    Err(problem) => list.problems.push(format!("{}: {problem}", at())),
                }
            }
        }
    }
}

/// `Keyword rest`, `Keyword=rest` or `Keyword = rest`.
fn split_keyword(line: &str) -> (&str, &str) {
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    (keyword, rest.trim())
}

/// Arguments split at blanks; double quotes keep blanks inside one word. A
/// `#` starting a word ends the line, as in `ssh`.
fn split_words(text: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else {
            return Ok(words);
        };
        if first == '#' {
            return Ok(words);
        }
        let mut word = String::new();
        if first == '"' {
            chars.next();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some(c) => word.push(c),
                    None => return Err("a quote is not closed".to_string()),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                word.push(c);
            }
        }
        words.push(word);
    }
}

/// A name that is one server: no pattern (`*`, `?`), no negation (`!`).
fn is_single_host(word: &str) -> bool {
    is_safe_host(word) && !word.contains(['*', '?', '!', '%'])
}

/// A host that `ssh` takes as a host: not empty, no blank or control
/// character, and not starting with `-`, which `ssh` would read as an option.
pub(crate) fn is_safe_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && !host.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The files an `Include` names: `~` expanded, relative to `~/.ssh`, and
/// patterns in the file name matched, in name order.
fn included_files(word: &str, ssh_dir: &Path, home: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let path = match word.strip_prefix("~/").or_else(|| word.strip_prefix("~\\")) {
        Some(rest) => match home {
            Some(home) => home.join(rest),
            None => return Err(format!("Include {word}: no home folder")),
        },
        None => {
            let path = PathBuf::from(word);
            if path.is_absolute() {
                path
            } else {
                ssh_dir.join(path)
            }
        }
    };
    let folder = path.parent().unwrap_or(Path::new("."));
    if folder.to_string_lossy().contains(['*', '?']) {
        return Err(format!(
            "Include {word}: patterns in folder names are not read"
        ));
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Ok(Vec::new());
    };
    if !name.contains(['*', '?']) {
        return Ok(vec![path]);
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Ok(Vec::new());
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|entry| glob_matches(name, entry))
        })
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    Ok(files)
}

/// `*` any run of characters, `?` one character.
fn glob_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let (mut star, mut resume) = (None, 0);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            resume = n;
            p += 1;
        } else if let Some(at) = star {
            p = at + 1;
            resume += 1;
            n = resume;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// `ssh` options that take a value, from ssh(1).
const OPTIONS_WITH_A_VALUE: &str = "BbcDEeFIiJLlmOopQRSWw";

/// Where `ssh` connects to, from its command line: the first argument that
/// is not an option or an option's value. `None` for another program, or
/// when no destination can be told.
pub(crate) fn ssh_destination(argv: &[String]) -> Option<String> {
    let (program, args) = argv.split_first()?;
    if crate::profiles::program_name(program) != "ssh" {
        return None;
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            return args.next().filter(|host| is_safe_host(host)).cloned();
        }
        let Some(flags) = arg.strip_prefix('-').filter(|flags| !flags.is_empty()) else {
            return Some(arg.clone()).filter(|host| is_safe_host(host));
        };
        for (at, flag) in flags.char_indices() {
            if OPTIONS_WITH_A_VALUE.contains(flag) {
                // The value is the rest of this argument, or the next one.
                if at + flag.len_utf8() == flags.len() {
                    args.next();
                }
                break;
            }
        }
    }
    None
}

/// The server an `ssh` in the foreground of a pane connects to.
pub(crate) fn ssh_destination_in_job(job: &crate::platform::ForegroundJob) -> Option<String> {
    job.processes
        .iter()
        .find_map(|process| process.argv.as_deref().and_then(ssh_destination))
}

/// How a host is named in the shell list.
pub(crate) fn profile_name(host: &str) -> String {
    format!("{host} (ssh)")
}

/// The shell-list entry that connects to `host`.
pub(crate) fn host_profile(host: &str, config: &SshConfig) -> ShellProfile {
    ShellProfile {
        ssh_host: Some(host.to_string()),
        ..ShellProfile::new(profile_name(host), config.program()).with_args([host])
    }
}

/// The servers of the user's SSH config as shell-list entries, unless
/// `[ssh] hosts = false`, and what could not be read.
pub(crate) fn host_profiles(config: &SshConfig) -> (Vec<ShellProfile>, Vec<String>) {
    if !config.hosts {
        return (Vec::new(), Vec::new());
    }
    let list = user_hosts();
    let profiles = list
        .hosts
        .iter()
        .map(|host| host_profile(host, config))
        .collect();
    (profiles, list.problems)
}

pub(crate) mod session;

#[cfg(test)]
mod tests;
