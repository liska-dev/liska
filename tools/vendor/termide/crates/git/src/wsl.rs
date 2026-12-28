//! Liska: git for folders that live inside a WSL distribution.
//!
//! A Windows program sees such a folder as `\\wsl$\<distro>\home\me\src`
//! (or `\\wsl.localhost\...`). Git for Windows refuses those repositories
//! ("dubious ownership") and reads file modes and links wrongly, so git is
//! run inside the distribution through `wsl.exe`, and paths are translated on
//! the way in and out.
//!
//! The translation is plain text work, tested on every system; it is only
//! used on Windows, where `\\wsl$` means something.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder inside a distribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WslDir {
    /// How Windows spells the distribution's root, without a trailing
    /// separator: `\\wsl$\Ubuntu`.
    root: String,
    distro: String,
    /// The folder as the distribution spells it: `/home/me/src`.
    linux: String,
}

/// The variables the git commands of this crate set, which `wsl.exe` hands on
/// only when they are listed.
const PASSED_VARIABLES: &str = "GIT_TERMINAL_PROMPT/u:GIT_EDITOR/u:GIT_SEQUENCE_EDITOR/u:\
     GIT_LITERAL_PATHSPECS/u:GIT_INDEX_FILE/u:LC_ALL/u:\
     LISKA_GIT_EMPTY/u:LISKA_GIT_FALSE/u:LISKA_GIT_DIRTY/u:GIT_NO_LAZY_FETCH/u";

impl WslDir {
    /// `dir` as a folder inside a distribution; always `None` off Windows.
    pub(crate) fn of(dir: &Path) -> Option<Self> {
        if cfg!(windows) {
            Self::parse(&dir.to_string_lossy())
        } else {
            None
        }
    }

    fn parse(path: &str) -> Option<Self> {
        let plain = path.replace('/', "\\");
        // `canonicalize` writes a share as `\\?\UNC\server\share`.
        let (lead, rest) = [r"\\?\UNC\", r"\\"]
            .iter()
            .find_map(|lead| Some((*lead, plain.strip_prefix(lead)?)))?;
        let mut parts = rest.split('\\').filter(|part| !part.is_empty());
        let server = parts.next()?;
        if !server.eq_ignore_ascii_case("wsl$") && !server.eq_ignore_ascii_case("wsl.localhost") {
            return None;
        }
        let distro = parts.next()?;
        // It becomes an argument of wsl.exe, where it must not read as an option.
        if distro.starts_with('-') {
            return None;
        }
        let inside: Vec<&str> = parts.collect();
        Some(Self {
            root: format!("{lead}{server}\\{distro}"),
            distro: distro.to_string(),
            linux: format!("/{}", inside.join("/")),
        })
    }

    /// This folder as the distribution names it.
    pub(crate) fn linux_path(&self) -> &str {
        &self.linux
    }

    /// `wsl.exe` set up to run `git` in this folder; git's arguments follow.
    /// `--exec` starts git itself, with no shell in between.
    pub(crate) fn git(&self) -> Command {
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut cmd = Command::new(Path::new(&system).join("System32").join("wsl.exe"));
        cmd.args(["-d", &self.distro, "--cd", &self.linux, "--exec", "git"])
            .env("WSLENV", PASSED_VARIABLES);
        cmd
    }

    /// `args` for a git inside the distribution: paths under the
    /// distribution's root lose it, and `\` becomes `/`. Options, and the
    /// arguments of commands that take text rather than paths, stay as they
    /// are.
    pub(crate) fn args(&self, args: Vec<String>, subcommand: Option<&str>) -> Vec<String> {
        if matches!(subcommand, Some("commit" | "config" | "stash" | "tag")) {
            return args;
        }
        args.into_iter()
            .map(|arg| {
                if arg.starts_with('-') || !arg.contains('\\') {
                    return arg;
                }
                let inside = self.strip_roots(&arg).unwrap_or(arg);
                inside.replace('\\', "/")
            })
            .collect()
    }

    /// `arg` without the distribution's root, in any of its spellings,
    /// wherever it starts: a path, or a pathspec such as `:(literal)\\wsl$\...`.
    fn strip_roots(&self, arg: &str) -> Option<String> {
        let at = arg.find(r"\\")?;
        let (magic, path) = arg.split_at(at);
        let inside =
            Self::parse(path).filter(|dir| dir.distro.eq_ignore_ascii_case(&self.distro))?;
        Some(format!("{magic}{}", inside.linux))
    }

    /// An absolute path git printed, as Windows spells it, with the same
    /// root as this folder so that one is found inside the other.
    pub(crate) fn windows_path(&self, printed: &str) -> PathBuf {
        if printed.starts_with('/') {
            PathBuf::from(format!("{}{}", self.root, printed.replace('/', "\\")))
        } else {
            PathBuf::from(printed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(path: &str) -> WslDir {
        WslDir::parse(path).expect("a WSL folder")
    }

    #[test]
    fn folders_inside_a_distribution_are_recognised_in_every_spelling() {
        for path in [
            r"\\wsl$\Ubuntu\home\me\src",
            r"\\wsl.localhost\Ubuntu\home\me\src",
            r"\\WSL$\Ubuntu\home\me\src\",
            r"\\?\UNC\wsl$\Ubuntu\home\me\src",
            "//wsl$/Ubuntu/home/me/src",
        ] {
            assert_eq!(dir(path).linux, "/home/me/src", "{path}");
            assert_eq!(dir(path).distro, "Ubuntu", "{path}");
        }
        assert_eq!(dir(r"\\wsl$\Ubuntu").linux, "/");
        for path in [
            r"C:\src",
            r"\\server\share\src",
            r"\\wsl$",
            "/home/me",
            r"\\wsl$\-e\home",
        ] {
            assert_eq!(WslDir::parse(path), None, "{path}");
        }
    }

    #[test]
    fn paths_in_arguments_are_translated_and_text_is_not() {
        let repo = dir(r"\\wsl$\Ubuntu\home\me\src");
        let args = |list: &[&str], sub| {
            repo.args(list.iter().map(|s| (*s).to_string()).collect(), Some(sub))
        };
        assert_eq!(
            args(
                &[
                    "add",
                    "--",
                    r":(literal)\\wsl.localhost\Ubuntu\home\me\src\a b.rs",
                    r"src\main.rs",
                ],
                "add"
            ),
            ["add", "--", ":(literal)/home/me/src/a b.rs", "src/main.rs"]
        );
        assert_eq!(
            args(&["show", r"HEAD:src\x.rs"], "show")[1],
            "HEAD:src/x.rs"
        );
        let message = r"fix C:\path and \n";
        assert_eq!(args(&["commit", "-m", message], "commit")[2], message);
    }

    #[test]
    fn printed_paths_come_back_under_the_same_root() {
        let repo = dir(r"\\?\UNC\wsl$\Ubuntu\home\me\src\deep");
        assert_eq!(
            repo.windows_path("/home/me/src"),
            PathBuf::from(r"\\?\UNC\wsl$\Ubuntu\home\me\src")
        );
        assert_eq!(repo.windows_path("src/a.rs"), PathBuf::from("src/a.rs"));
    }
}
