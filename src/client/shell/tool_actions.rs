//! Tool-pane actions of the client shell: "Open files here" and "Open git
//! here" from the pane right-click menu and from the `open_files` /
//! `open_git` key bindings. Both ask the server to start the tool in a new
//! pane split to the right of the source pane, in that pane's folder.

use crate::api::schema::{Method, SplitDirection, ToolName, ToolStartParams};

use super::{ClientEndpointNoticeKind, ClientShellState};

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

impl ClientShellState {
    /// The tools show this computer. Opened from a pane that works on a
    /// server, they say so, and then open here all the same.
    pub(super) fn note_tool_beside_server(&mut self, from_pane: Option<&str>) {
        let host = self
            .snapshot
            .as_deref()
            .and_then(|snapshot| {
                snapshot
                    .panes
                    .iter()
                    .find(|pane| Some(pane.pane_id.as_str()) == from_pane)
            })
            .and_then(|pane| pane.ssh_host.clone());
        let Some(host) = host else {
            return;
        };
        self.push_endpoint_notice(
            ClientEndpointNoticeKind::Info,
            format!("server:{host}"),
            format!("Not on {host}"),
            format!("Files and git show this computer, not {host}."),
        );
    }
}
