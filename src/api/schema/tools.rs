//! Tool panes (SPEC 6.2, 6.3): starting a tool, opening a file from a tool
//! pane, and a tool reporting unsaved changes.

use serde::{Deserialize, Serialize};

use super::common::SplitDirection;
use super::panes::PaneInfo;

/// A built-in tool of the `liska-tools` binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolName {
    Files,
    Git,
    Edit,
    View,
    Diff,
}

fn default_true() -> bool {
    true
}

fn default_split_right() -> SplitDirection {
    SplitDirection::Right
}

/// Start a tool in a new pane split from `from_pane_id` (default: the
/// focused pane).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolStartParams {
    pub tool: ToolName,
    /// Folder or file to open. Defaults to the source pane's current folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pane_id: Option<String>,
    #[serde(default = "default_split_right")]
    pub direction: SplitDirection,
    /// `edit` only: the line to put the cursor on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// `diff` only: show the staged diff.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub staged: bool,
    #[serde(default = "default_true")]
    pub focus: bool,
}

/// What `tool.open` should show.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum ToolOpenKind {
    /// The user's editor: `[tools] editor`, `$VISUAL`, `$EDITOR` (as seen by
    /// the server), then the built-in editor.
    #[default]
    Edit,
    /// The built-in viewer.
    Preview,
    /// The git diff of the path.
    Diff,
}

/// Open a file from a tool pane in its neighbouring pane (SPEC 6.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolOpenParams {
    /// The pane that asks. Must exist.
    pub from_pane_id: String,
    #[serde(default)]
    pub kind: ToolOpenKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub staged: bool,
    pub path: String,
}

/// A tool reports whether it has unsaved changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolStateParams {
    pub pane_id: String,
    pub dirty: bool,
}

/// Where `tool.open` put the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolOpenPlacement {
    /// A new pane split to the right of the caller.
    Split,
    /// The pane this caller opened before, restarted with the new command.
    Reused,
    /// A new tab next to the remembered pane's tab.
    NewTab,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolOpenResult {
    pub pane: PaneInfo,
    pub placement: ToolOpenPlacement,
    /// `edit`, `view`, `diff` or `external_editor`.
    pub program: String,
    pub argv: Vec<String>,
}
