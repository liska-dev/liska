//! Tool panes: the `liska-tools` programs (file manager, git status, viewer,
//! editor, diff) and external editors that Liska starts in ordinary panes.
//!
//! This module holds the parts that need no running server: finding the tools
//! binary, building argument lists, the editor rule of SPEC 6.3 and the WSL
//! path translation of SPEC 6.4. Placement lives in `app/api/tools.rs`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub(crate) mod wsl;

/// Overrides where `liska-tools` is looked for. Wins over `[tools] path`.
pub(crate) const TOOLS_PATH_ENV_VAR: &str = "LISKA_TOOLS_PATH";

/// `[tools] editor` value that selects the built-in editor even when
/// `$VISUAL` or `$EDITOR` is set.
pub(crate) const BUILTIN_EDITOR: &str = "builtin";

/// The `[tools]` section of the config file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ToolsConfig {
    /// Path of the `liska-tools` executable. Empty means: next to `liska`.
    pub path: String,
    /// Editor command for "open file", split shell-style and run without a
    /// shell, with the file path appended. Empty means `$VISUAL`, then
    /// `$EDITOR`, then the built-in editor. "builtin" forces the built-in one.
    pub editor: String,
}

/// What runs in a tool pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolKind {
    Files,
    Git,
    Edit,
    View,
    Diff,
    /// The user's own editor (config, `$VISUAL` or `$EDITOR`).
    ExternalEditor,
}

impl ToolKind {
    /// What the pane's frame calls it.
    pub(crate) fn frame_name(self) -> &'static str {
        self.subcommand().unwrap_or("editor")
    }

    /// The `liska-tools` subcommand, or `None` for an external editor.
    pub(crate) fn subcommand(self) -> Option<&'static str> {
        match self {
            Self::Files => Some("files"),
            Self::Git => Some("git"),
            Self::Edit => Some("edit"),
            Self::View => Some("view"),
            Self::Diff => Some("diff"),
            Self::ExternalEditor => None,
        }
    }

    pub(crate) fn is_builtin(self) -> bool {
        self.subcommand().is_some()
    }
}

/// Server-side record of a pane that was created to run a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolPane {
    pub kind: ToolKind,
    /// The complete argument list the pane was started with, program first.
    pub argv: Vec<String>,
    /// The folder or file the tool was opened on.
    pub path: PathBuf,
    /// The pane whose `liska open` created this pane. Not persisted.
    pub opened_by: Option<crate::layout::PaneId>,
    /// Orders the panes one caller opened; the highest is the remembered one.
    pub open_seq: u64,
    /// Last `tool-state --dirty` report. Not persisted.
    pub dirty: bool,
}

impl ToolPane {
    /// Whether a later open from the same caller may replace this pane's
    /// program. External editors cannot be asked about unsaved changes, and a
    /// built-in editor that reported unsaved changes is never replaced.
    pub(crate) fn replaceable(&self) -> bool {
        match self.kind {
            ToolKind::ExternalEditor => false,
            ToolKind::Edit => !self.dirty,
            ToolKind::Files | ToolKind::Git | ToolKind::View | ToolKind::Diff => true,
        }
    }

    /// Pane title to show while the tool has unsaved changes.
    pub(crate) fn modified_title(&self, current: Option<String>) -> Option<String> {
        if !self.dirty {
            return current;
        }
        let base = current.unwrap_or_else(|| {
            self.path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.path.display().to_string())
        });
        Some(format!("{base} [+]"))
    }
}

/// A request to start one of the built-in tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuiltinTool {
    pub kind: ToolKind,
    pub path: Option<PathBuf>,
    pub line: Option<u32>,
    pub staged: bool,
}

impl BuiltinTool {
    /// Arguments for `liska-tools`, without the program. The path always
    /// follows `--`, so a path that starts with `-` is never read as an option.
    pub(crate) fn args(&self) -> Vec<String> {
        let mut args = vec![self
            .kind
            .subcommand()
            .expect("built-in tool kind")
            .to_string()];
        if self.kind == ToolKind::Edit {
            if let Some(line) = self.line {
                args.push("--line".into());
                args.push(line.to_string());
            }
        }
        if self.kind == ToolKind::Diff && self.staged {
            args.push("--staged".into());
        }
        if let Some(path) = &self.path {
            args.push("--".into());
            args.push(path.to_string_lossy().into_owned());
        }
        args
    }
}

fn tools_binary_name() -> &'static str {
    if cfg!(windows) {
        "liska-tools.exe"
    } else {
        "liska-tools"
    }
}

/// Where `liska-tools` is expected and why, without checking that it exists.
fn tools_binary_candidate(
    env_override: Option<std::ffi::OsString>,
    config_path: &str,
    liska_executable: Option<PathBuf>,
) -> Result<(PathBuf, String), String> {
    if let Some(path) = env_override.filter(|value| !value.is_empty()) {
        return Ok((PathBuf::from(path), format!("${TOOLS_PATH_ENV_VAR}")));
    }
    if !config_path.trim().is_empty() {
        return Ok((
            crate::worktree::expand_tilde_path(config_path.trim()),
            "[tools] path in the config file".into(),
        ));
    }
    let Some(executable) = liska_executable else {
        return Err(format!(
            "liska-tools not found: the liska executable's folder is unknown; set {TOOLS_PATH_ENV_VAR} or [tools] path"
        ));
    };
    let folder = executable.parent().unwrap_or_else(|| Path::new("."));
    Ok((
        folder.join(tools_binary_name()),
        "next to the liska executable".into(),
    ))
}

/// Finds `liska-tools`: `$LISKA_TOOLS_PATH`, then `[tools] path`, then the
/// folder of the running `liska`. The error is one line naming the place.
pub(crate) fn resolve_tools_binary(config_path: &str) -> Result<PathBuf, String> {
    resolve_tools_binary_from(
        std::env::var_os(TOOLS_PATH_ENV_VAR),
        config_path,
        crate::platform::launch_executable().ok(),
    )
}

fn resolve_tools_binary_from(
    env_override: Option<std::ffi::OsString>,
    config_path: &str,
    liska_executable: Option<PathBuf>,
) -> Result<PathBuf, String> {
    let (path, source) = tools_binary_candidate(env_override, config_path, liska_executable)?;
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!(
            "liska-tools not found at {} ({source}); set {TOOLS_PATH_ENV_VAR} or [tools] path",
            path.display()
        ))
    }
}

/// On session restore the saved program path may be stale (Liska was moved or
/// updated). Returns the argument list to rerun a saved tool pane with.
pub(crate) fn restore_argv(kind: ToolKind, saved: &[String]) -> Option<Vec<String>> {
    let (program, rest) = saved.split_first()?;
    if !kind.is_builtin() {
        return Some(saved.to_vec());
    }
    let program = if std::env::var_os(TOOLS_PATH_ENV_VAR).is_some_and(|value| !value.is_empty())
        || !Path::new(program).is_file()
    {
        resolve_tools_binary("")
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| program.clone())
    } else {
        program.clone()
    };
    let mut argv = vec![program];
    argv.extend(rest.iter().cloned());
    Some(argv)
}

/// The editor rule of SPEC 6.3. Returns the external editor's argument list
/// (without the file), or `None` for the built-in editor.
///
/// `visual` and `editor` are the values of `$VISUAL` and `$EDITOR`. The server
/// decides, so they are read from the environment the Liska *server* was
/// started in, not from the pane that asks.
pub(crate) fn external_editor_command(
    config_editor: &str,
    visual: Option<&str>,
    editor: Option<&str>,
) -> Result<Option<Vec<String>>, String> {
    let config_editor = config_editor.trim();
    if config_editor.eq_ignore_ascii_case(BUILTIN_EDITOR) {
        return Ok(None);
    }
    for (source, value) in [
        ("[tools] editor", Some(config_editor)),
        ("$VISUAL", visual),
        ("$EDITOR", editor),
    ] {
        let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
            continue;
        };
        let argv = split_command(value).map_err(|err| format!("{source}: {err}"))?;
        if !argv.is_empty() {
            return Ok(Some(argv));
        }
    }
    Ok(None)
}

/// [`external_editor_command`] with the server's own environment.
pub(crate) fn external_editor_from_env(config_editor: &str) -> Result<Option<Vec<String>>, String> {
    let visual = std::env::var("VISUAL").ok();
    let editor = std::env::var("EDITOR").ok();
    external_editor_command(config_editor, visual.as_deref(), editor.as_deref())
}

/// Splits a command line into arguments the way a POSIX shell does for plain
/// words, single quotes, double quotes and backslashes. Nothing is expanded:
/// no variables, globs, substitutions or operators, so the result is safe to
/// run directly without a shell.
pub(crate) fn split_command(input: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => current.push(inner),
                        None => return Err("unterminated single quote".into()),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.peek() {
                            Some('"' | '\\') => current.push(chars.next().unwrap()),
                            _ => current.push('\\'),
                        },
                        Some(inner) => current.push(inner),
                        None => return Err("unterminated double quote".into()),
                    }
                }
            }
            // Outside quotes a backslash only escapes blanks, quotes and
            // itself, so Windows paths such as C:\Tools\ed.exe stay intact.
            '\\' => {
                in_word = true;
                match chars.peek() {
                    Some(' ' | '\t' | '\'' | '"' | '\\') => current.push(chars.next().unwrap()),
                    _ => current.push('\\'),
                }
            }
            ch if ch.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            ch => {
                in_word = true;
                current.push(ch);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    Ok(words)
}

/// The config file path handed to every pane as `LISKA_CONFIG_PATH`.
pub(crate) fn absolute_config_path() -> PathBuf {
    let path = crate::config::config_path();
    std::path::absolute(&path).unwrap_or(path)
}

/// Where the name of a previewed theme is for the tools of this session.
pub(crate) fn theme_preview_path() -> PathBuf {
    // A test must not write where the user's own Liska keeps its files.
    let path = if cfg!(test) {
        std::env::temp_dir().join(format!("liska-theme-preview-{}", std::process::id()))
    } else {
        crate::session::data_dir().join("theme-preview")
    };
    std::path::absolute(&path).unwrap_or(path)
}

/// Tell the tools about a previewed theme, or that there is none any more.
/// Replaced in one step, so that nobody reads half a name.
pub(crate) fn write_theme_preview(name: Option<&str>) {
    let path = theme_preview_path();
    let result = match name {
        Some(name) => {
            let new = path.with_extension("new");
            std::fs::write(&new, name).and_then(|()| std::fs::rename(&new, &path))
        }
        None => match std::fs::remove_file(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => result,
        },
    };
    if let Err(error) = result {
        tracing::warn!(%error, path = %path.display(), "tools cannot be told the previewed theme");
    }
}

/// Makes `path` absolute against `base` without touching the file system, so
/// it can never start with `-` when handed to another program.
pub(crate) fn absolute_path(path: &Path, base: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// The folder a tool pane starts in: the path itself for a folder, otherwise
/// the file's folder.
pub(crate) fn tool_cwd(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    path.parent()
        .filter(|parent| parent.is_dir())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_args_put_the_path_after_a_double_dash() {
        let tool = |kind, path: Option<&str>, line, staged| BuiltinTool {
            kind,
            path: path.map(PathBuf::from),
            line,
            staged,
        };
        assert_eq!(
            tool(ToolKind::Files, Some("/srv/app"), None, false).args(),
            ["files", "--", "/srv/app"]
        );
        assert_eq!(tool(ToolKind::Git, None, None, false).args(), ["git"]);
        assert_eq!(
            tool(ToolKind::Edit, Some("-rf"), Some(12), true).args(),
            ["edit", "--line", "12", "--", "-rf"]
        );
        assert_eq!(
            tool(ToolKind::View, Some("/a/b.md"), Some(3), true).args(),
            ["view", "--", "/a/b.md"]
        );
        assert_eq!(
            tool(ToolKind::Diff, Some("/a/b.rs"), None, true).args(),
            ["diff", "--staged", "--", "/a/b.rs"]
        );
    }

    #[test]
    fn tools_binary_lookup_order_is_env_then_config_then_sibling() {
        let exe = Some(PathBuf::from("/opt/liska/bin/liska"));
        let (path, source) =
            tools_binary_candidate(Some("/env/tools".into()), "/cfg/tools", exe.clone()).unwrap();
        assert_eq!(path, PathBuf::from("/env/tools"));
        assert!(source.contains(TOOLS_PATH_ENV_VAR));

        let (path, source) =
            tools_binary_candidate(Some("".into()), "/cfg/tools", exe.clone()).unwrap();
        assert_eq!(path, PathBuf::from("/cfg/tools"));
        assert!(source.contains("[tools] path"));

        let (path, _) = tools_binary_candidate(None, "  ", exe).unwrap();
        assert_eq!(
            path,
            PathBuf::from("/opt/liska/bin").join(tools_binary_name())
        );
    }

    #[test]
    fn missing_tools_binary_is_a_one_line_error_naming_the_place() {
        let err = resolve_tools_binary_from(
            None,
            "",
            Some(PathBuf::from("/nonexistent-liska-dir/liska")),
        )
        .unwrap_err();
        assert!(!err.contains('\n'));
        assert!(err.contains("/nonexistent-liska-dir"), "{err}");
        assert!(err.contains("next to the liska executable"), "{err}");

        let err =
            resolve_tools_binary_from(Some("/nope/liska-tools".into()), "", None).unwrap_err();
        assert!(err.contains("/nope/liska-tools") && err.contains(TOOLS_PATH_ENV_VAR));
    }

    #[test]
    fn editor_rule_prefers_config_then_visual_then_editor_then_builtin() {
        let argv = |words: &[&str]| Some(words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(
            external_editor_command("hx", Some("vim"), Some("nano")).unwrap(),
            argv(&["hx"])
        );
        assert_eq!(
            external_editor_command("", Some("code --wait"), Some("nano")).unwrap(),
            argv(&["code", "--wait"])
        );
        assert_eq!(
            external_editor_command("  ", Some(" "), Some("nano")).unwrap(),
            argv(&["nano"])
        );
        assert_eq!(external_editor_command("", None, None).unwrap(), None);
        assert_eq!(
            external_editor_command("builtin", Some("vim"), Some("nano")).unwrap(),
            None
        );
        assert!(external_editor_command("vim 'oops", None, None)
            .unwrap_err()
            .contains("[tools] editor"));
    }

    #[test]
    fn split_command_handles_quotes_and_never_expands() {
        assert_eq!(
            split_command(r#"nvim -c 'set nu' "+call Foo(\"x\")" a\ b"#).unwrap(),
            ["nvim", "-c", "set nu", "+call Foo(\"x\")", "a b"]
        );
        assert_eq!(
            split_command("ed $HOME; rm -rf * `id` | x").unwrap(),
            ["ed", "$HOME;", "rm", "-rf", "*", "`id`", "|", "x"]
        );
        assert_eq!(
            split_command(r#""C:\Program Files\Ed\ed.exe" C:\tmp\x -w ''"#).unwrap(),
            [r"C:\Program Files\Ed\ed.exe", r"C:\tmp\x", "-w", ""]
        );
        assert!(split_command("  ").unwrap().is_empty());
        assert!(split_command("a \"b").is_err());
    }

    #[test]
    fn dirty_editor_and_external_editor_are_not_replaceable() {
        let mut pane = ToolPane {
            kind: ToolKind::Edit,
            argv: vec!["liska-tools".into()],
            path: PathBuf::from("/a/notes.md"),
            opened_by: None,
            open_seq: 1,
            dirty: false,
        };
        assert!(pane.replaceable());
        assert_eq!(pane.modified_title(None), None);
        pane.dirty = true;
        assert!(!pane.replaceable());
        assert_eq!(pane.modified_title(None).as_deref(), Some("notes.md [+]"));
        assert_eq!(
            pane.modified_title(Some("my edit".into())).as_deref(),
            Some("my edit [+]")
        );
        pane.dirty = false;
        pane.kind = ToolKind::ExternalEditor;
        assert!(!pane.replaceable());
        pane.kind = ToolKind::View;
        pane.dirty = true;
        assert!(pane.replaceable());
    }

    #[test]
    fn restore_argv_keeps_external_editors_and_existing_programs() {
        let saved = vec!["vim".to_string(), "/a/b".to_string()];
        assert_eq!(
            restore_argv(ToolKind::ExternalEditor, &saved),
            Some(saved.clone())
        );
        assert_eq!(restore_argv(ToolKind::Files, &[]), None);
    }
}
