//! Shell profiles (SPEC 6.1).
//!
//! A profile is a named way to start a pane: a program, its arguments, an
//! optional starting folder and extra environment variables. Profiles live in
//! `config.toml` as `[[profiles]]` tables next to the top-level
//! `default_profile` key; the config file is the single source of truth.
//!
//! This module holds the model and the pure selection logic. Detection lives
//! in [`detect`], config-file edits in [`config_edit`] and the
//! `liska profiles` command in [`cli`].

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub(crate) mod cli;
pub(crate) mod config_edit;
pub(crate) mod detect;
#[cfg(test)]
mod tests;

/// One `[[profiles]]` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellProfile {
    /// Name shown in the picker and accepted by `--profile`.
    pub name: String,
    /// Program to start: an absolute path or a name found on `PATH`.
    pub command: String,
    /// Arguments passed to the program. When empty the pane is launched
    /// exactly like `[terminal] default_shell = command` (login-shell mode and
    /// PowerShell folder reporting apply); when set the program is started
    /// with exactly these arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Starting folder. Unset means the usual new-pane folder rule applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Extra environment variables for the pane.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// The server, for an entry made from the user's SSH config
    /// ([`crate::ssh_hosts`]). Such entries are never written to the config file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_host: Option<String>,
}

impl ShellProfile {
    pub(crate) fn new(name: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: command.into(),
            ..Self::default()
        }
    }

    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    pub(crate) fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Starting folder with `~` expanded, when the profile sets one.
    pub(crate) fn start_dir(&self) -> Option<PathBuf> {
        self.cwd
            .as_deref()
            .map(str::trim)
            .filter(|cwd| !cwd.is_empty())
            .map(crate::worktree::expand_tilde_path)
    }

    /// The command line as shown to people.
    pub(crate) fn command_line(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Whether the program can be found right now.
    pub(crate) fn is_available(&self) -> bool {
        resolve_program(
            &self.command,
            std::env::var_os("PATH").as_deref(),
            cfg!(windows),
            &|path| is_launchable_file(path),
        )
        .is_some()
    }
}

/// Accepts the `profiles` array leniently: entries that are not a table with a
/// non-empty `name` and `command` are dropped instead of failing the whole
/// config file.
pub(crate) fn deserialize_profiles<'de, D>(deserializer: D) -> Result<Vec<ShellProfile>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Vec::<toml::Value>::deserialize(deserializer)?;
    Ok(profiles_from_values(&raw))
}

pub(crate) fn profiles_from_values(values: &[toml::Value]) -> Vec<ShellProfile> {
    let mut profiles: Vec<ShellProfile> = Vec::new();
    for value in values {
        let Ok(profile) = value.clone().try_into::<ShellProfile>() else {
            continue;
        };
        if profile.name.trim().is_empty() || profile.command.trim().is_empty() {
            continue;
        }
        if profiles.iter().any(|known| known.name == profile.name) {
            continue;
        }
        profiles.push(profile);
    }
    profiles
}

/// Lower-case program name without folder and without `.exe`, for either
/// path style (Windows paths are compared from Linux tests too).
pub(crate) fn program_name(command: &str) -> String {
    let name = command
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(command)
        .to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

pub(crate) fn find_profile<'a>(
    profiles: &'a [ShellProfile],
    name: &str,
) -> Option<&'a ShellProfile> {
    profiles
        .iter()
        .find(|profile| profile.name == name)
        .or_else(|| {
            profiles
                .iter()
                .find(|profile| profile.name.eq_ignore_ascii_case(name))
        })
}

/// The profile used when none is named (SPEC 6.1): `default_profile` when it
/// names an existing profile; otherwise PowerShell 7, then Windows PowerShell,
/// on Windows, and the login shell elsewhere. `None` means "no profile fits":
/// the caller falls back to `[terminal] default_shell`.
pub(crate) fn select_default_profile<'a>(
    profiles: &'a [ShellProfile],
    configured: Option<&str>,
    target_windows: bool,
    login_shell: Option<&str>,
    canonicalize: &dyn Fn(&str) -> Option<String>,
) -> Option<&'a ShellProfile> {
    if let Some(profile) = configured
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .and_then(|name| find_profile(profiles, name))
    {
        return Some(profile);
    }
    if target_windows {
        return ["pwsh", "powershell"].iter().find_map(|wanted| {
            profiles
                .iter()
                .find(|profile| program_name(&profile.command) == *wanted)
        });
    }
    let login_shell = login_shell
        .map(str::trim)
        .filter(|shell| !shell.is_empty())?;
    // Only the same file counts. A profile that merely shares the login
    // shell's file name may be a different build of it, and the caller's
    // fallback launches `$SHELL` itself, which is always right.
    let login_canonical = canonicalize(login_shell);
    profiles
        .iter()
        .find(|profile| profile.command == login_shell)
        .or_else(|| {
            login_canonical.as_ref().and_then(|login| {
                profiles
                    .iter()
                    .find(|profile| canonicalize(&profile.command).as_ref() == Some(login))
            })
        })
}

/// [`select_default_profile`] for the machine this process runs on.
pub(crate) fn default_profile<'a>(
    profiles: &'a [ShellProfile],
    configured: Option<&str>,
) -> Option<&'a ShellProfile> {
    let login_shell = std::env::var("SHELL").ok();
    select_default_profile(
        profiles,
        configured,
        cfg!(windows),
        login_shell.as_deref(),
        &real_canonicalize,
    )
}

pub(crate) fn real_canonicalize(path: &str) -> Option<String> {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|path| path.into_os_string().into_string().ok())
}

/// Finds the file a profile command would start. A command with a folder part
/// must exist as written (also with `.exe` appended on Windows); a bare name
/// is searched on `PATH`.
pub(crate) fn resolve_program(
    command: &str,
    path: Option<&OsStr>,
    target_windows: bool,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let extensions: &[&str] = if target_windows {
        &["", ".exe", ".cmd", ".bat", ".com"]
    } else {
        &[""]
    };
    let has_folder = command.contains('/') || (target_windows && command.contains(['\\', ':']));
    let candidates = |base: PathBuf| {
        extensions.iter().map(move |extension| {
            let mut candidate = base.clone().into_os_string();
            candidate.push(extension);
            PathBuf::from(candidate)
        })
    };
    if has_folder {
        return candidates(PathBuf::from(command)).find(|candidate| is_file(candidate));
    }
    path.into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| candidates(dir.join(command)))
        .find(|candidate| is_file(candidate))
}

fn is_launchable_file(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// What the picker and `liska profiles list` show for one profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProfileStatus {
    pub(crate) profile: ShellProfile,
    pub(crate) available: bool,
    pub(crate) is_default: bool,
}

pub(crate) fn profile_statuses(
    profiles: &[ShellProfile],
    configured_default: Option<&str>,
) -> Vec<ProfileStatus> {
    let default_name = default_profile(profiles, configured_default).map(|profile| &profile.name);
    profiles
        .iter()
        .map(|profile| ProfileStatus {
            profile: profile.clone(),
            available: profile.is_available(),
            is_default: Some(&profile.name) == default_name,
        })
        .collect()
}

/// The profile a new pane gets when none is named, or `None` to launch
/// `[terminal] default_shell` the way herdr always did.
///
/// A configured `default_profile` wins. Without one, an explicit
/// `default_shell` keeps deciding; only when both are unset does the implicit
/// default of [`select_default_profile`] apply, and only if its program can
/// be found.
pub(crate) fn effective_default_profile(
    profiles: &[ShellProfile],
    configured_default: Option<&str>,
    default_shell: &str,
) -> Option<ShellProfile> {
    if let Some(profile) = configured_default
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .and_then(|name| find_profile(profiles, name))
    {
        return Some(profile.clone());
    }
    if !default_shell.trim().is_empty() {
        return None;
    }
    default_profile(profiles, None)
        .filter(|profile| profile.is_available())
        .cloned()
}

/// [`effective_default_profile`] straight from a loaded config.
pub(crate) fn startup_default_profile(config: &crate::config::Config) -> Option<ShellProfile> {
    let configured = config.default_profile.as_deref();
    effective_default_profile(
        &profiles_for_name(&config.profiles, &config.ssh, configured),
        configured,
        &config.terminal.default_shell,
    )
}

/// `profiles` followed by the servers of the user's SSH config whose names
/// they do not take.
pub(crate) fn with_hosts(
    profiles: &[ShellProfile],
    ssh: &crate::ssh_hosts::SshConfig,
) -> Vec<ShellProfile> {
    let (hosts, _problems) = crate::ssh_hosts::host_profiles(ssh);
    let mut all = profiles.to_vec();
    all.extend(
        hosts
            .into_iter()
            .filter(|host| find_profile(profiles, &host.name).is_none()),
    );
    all
}

/// The profiles to look `name` up in: the SSH config is read only when the
/// config file has no profile of that name.
fn profiles_for_name(
    profiles: &[ShellProfile],
    ssh: &crate::ssh_hosts::SshConfig,
    name: Option<&str>,
) -> Vec<ShellProfile> {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if find_profile(profiles, name).is_none() => with_hosts(profiles, ssh),
        _ => profiles.to_vec(),
    }
}

/// Why a named profile cannot be used for a new pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProfileError {
    NotFound(String),
    ProgramNotFound { name: String, command: String },
    InvalidSshHost(String),
    ProfileAndSsh,
}

impl ProfileError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "profile_not_found",
            Self::ProgramNotFound { .. } => "profile_program_not_found",
            Self::InvalidSshHost(_) => "invalid_ssh_host",
            Self::ProfileAndSsh => "invalid_profile_request",
        }
    }
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(name) => write!(f, "profile {name:?} not found"),
            Self::ProgramNotFound { name, command } => {
                write!(f, "profile {name:?}: program {command:?} not found")
            }
            Self::InvalidSshHost(host) => write!(
                f,
                "{host:?} is not a host for ssh: no blanks, and no leading \"-\""
            ),
            Self::ProfileAndSsh => write!(f, "name a profile or an ssh host, not both"),
        }
    }
}

impl crate::app::state::AppState {
    /// The profiles of the config file, followed by the servers of the user's
    /// SSH config that do not share a name with one of them.
    pub(crate) fn profiles_with_hosts(&self) -> Vec<ShellProfile> {
        with_hosts(&self.profiles, &self.ssh)
    }

    /// Profile for a new pane that names none.
    pub(crate) fn default_shell_profile(&self) -> Option<ShellProfile> {
        let configured = self.default_profile.as_deref();
        effective_default_profile(
            &profiles_for_name(&self.profiles, &self.ssh, configured),
            configured,
            &self.default_shell,
        )
    }

    /// Profile for a new pane from `--profile` or `--ssh HOST`. A host need
    /// not be in the SSH config: `ssh` itself decides what it reaches.
    pub(crate) fn resolve_launch_profile(
        &self,
        profile: Option<&str>,
        ssh: Option<&str>,
    ) -> Result<Option<ShellProfile>, ProfileError> {
        let Some(host) = ssh.map(str::trim) else {
            return self.resolve_shell_profile(profile);
        };
        if profile.is_some_and(|name| !name.trim().is_empty()) {
            return Err(ProfileError::ProfileAndSsh);
        }
        if !crate::ssh_hosts::is_safe_host(host) {
            return Err(ProfileError::InvalidSshHost(host.to_string()));
        }
        let server = crate::ssh_hosts::host_profile(host, &self.ssh);
        if !server.is_available() {
            return Err(ProfileError::ProgramNotFound {
                name: server.name,
                command: server.command,
            });
        }
        Ok(Some(server))
    }

    /// Profile for a new pane: the named one, which must exist and have a
    /// program that can be found, or the default.
    pub(crate) fn resolve_shell_profile(
        &self,
        requested: Option<&str>,
    ) -> Result<Option<ShellProfile>, ProfileError> {
        let Some(name) = requested.map(str::trim).filter(|name| !name.is_empty()) else {
            return Ok(self.default_shell_profile());
        };
        let profiles = profiles_for_name(&self.profiles, &self.ssh, Some(name));
        let profile = find_profile(&profiles, name)
            .ok_or_else(|| ProfileError::NotFound(name.to_string()))?;
        if !profile.is_available() {
            return Err(ProfileError::ProgramNotFound {
                name: profile.name.clone(),
                command: profile.command.clone(),
            });
        }
        Ok(Some(profile.clone()))
    }
}
