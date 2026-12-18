//! Tool-pane actions of the client shell: "Open files here" and "Open git
//! here" from the pane right-click menu and from the `open_files` /
//! `open_git` key bindings. Both ask the server to start the tool in a new
//! pane split to the right of the source pane, in that pane's folder.

use crate::api::schema::{Method, SplitDirection, ToolName, ToolStartParams};

pub(super) fn tool_start_method(files: bool, from_pane_id: Option<String>) -> Method {
    Method::ToolStart(ToolStartParams {
        tool: if files {
            ToolName::Files
        } else {
            ToolName::Git
        },
        path: None,
        from_pane_id,
        direction: SplitDirection::Right,
        line: None,
        staged: false,
        focus: true,
    })
}
