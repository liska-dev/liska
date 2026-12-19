//! Tool panes on the server: starting a tool in a new pane, the "open file"
//! placement rules of SPEC 6.3, and the unsaved-changes flag.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ratatui::layout::Direction;

use crate::api::schema::{
    EventData, EventEnvelope, EventKind, ResponseResult, SplitDirection, ToolName, ToolOpenKind,
    ToolOpenParams, ToolOpenPlacement, ToolOpenResult, ToolStartParams, ToolStateParams,
};
use crate::app::App;
use crate::layout::PaneId;
use crate::tools::{BuiltinTool, ToolKind, ToolPane};

use super::responses::{encode_error, encode_success};

/// First-child share of the split made by the first open from a tool pane:
/// the tool keeps 30% of the width and the opened file gets about 70%.
const OPEN_SPLIT_CALLER_RATIO: f32 = 0.3;

/// A tool pane gets at least this many columns, frame included: enough for
/// file names to be told apart. The pane a file opens in gets a little more.
const TOOL_MIN_WIDTH: u16 = 32;
const OPENED_MIN_WIDTH: u16 = 40;
/// What the panes giving up columns for that keep.
const NEIGHBOUR_WIDTH: u16 = 24;

static NEXT_OPEN_SEQ: AtomicU64 = AtomicU64::new(1);

type ToolError = (&'static str, String);

/// How the width is shared when a tool pane is split off.
struct SplitRoom {
    /// First-child share of the split.
    ratio: f32,
    /// Least width of the pane that is split, when it is a tool itself.
    target: Option<u16>,
    /// Least width of the new pane.
    new_pane: u16,
}

fn kind_for(tool: ToolName) -> ToolKind {
    match tool {
        ToolName::Files => ToolKind::Files,
        ToolName::Git => ToolKind::Git,
        ToolName::Edit => ToolKind::Edit,
        ToolName::View => ToolKind::View,
        ToolName::Diff => ToolKind::Diff,
    }
}

fn program_name(kind: ToolKind) -> &'static str {
    kind.subcommand().unwrap_or("external_editor")
}

impl App {
    pub(super) fn handle_tool_start(&mut self, id: String, params: ToolStartParams) -> String {
        let source = match params.from_pane_id.as_deref() {
            Some(pane_id) => self.parse_pane_id(pane_id),
            None => self.state.active.and_then(|ws_idx| {
                let pane_id = self.state.workspaces.get(ws_idx)?.focused_pane_id()?;
                Some((ws_idx, pane_id))
            }),
        };
        let Some((ws_idx, source_pane)) = source else {
            return encode_error(id, "pane_not_found", "pane not found");
        };
        let kind = kind_for(params.tool);
        let source_cwd = self.tool_folder_for_pane(ws_idx, source_pane);
        let path = match params.path.as_deref().filter(|path| !path.is_empty()) {
            Some(path) => crate::tools::absolute_path(Path::new(path), &source_cwd),
            None if matches!(kind, ToolKind::Files | ToolKind::Git) => source_cwd.clone(),
            None => {
                return encode_error(
                    id,
                    "path_required",
                    format!("liska {} needs a file", program_name(kind)),
                )
            }
        };
        let tool = match self.builtin_tool_pane(BuiltinTool {
            kind,
            path: Some(path),
            line: params.line,
            staged: params.staged,
        }) {
            Ok(tool) => tool,
            Err((code, message)) => return encode_error(id, code, message),
        };
        let direction = match params.direction {
            SplitDirection::Right => Direction::Horizontal,
            SplitDirection::Down => Direction::Vertical,
        };
        let cwd = crate::tools::tool_cwd(&tool.path).unwrap_or(source_cwd);
        let room = SplitRoom {
            ratio: 0.5,
            target: None,
            new_pane: TOOL_MIN_WIDTH,
        };
        match self.split_tool_pane(
            ws_idx,
            source_pane,
            direction,
            room,
            tool,
            cwd,
            params.focus,
        ) {
            Ok(pane_id) => {
                let pane = self.pane_info(ws_idx, pane_id).unwrap();
                encode_success(id, ResponseResult::PaneInfo { pane })
            }
            Err((code, message)) => encode_error(id, code, message),
        }
    }

    pub(super) fn handle_tool_open(&mut self, id: String, params: ToolOpenParams) -> String {
        // Only an existing pane may ask; the id is never taken on trust.
        let Some((caller_ws, caller)) = self.parse_pane_id(&params.from_pane_id) else {
            return encode_error(
                id,
                "pane_not_found",
                format!("pane {} not found", params.from_pane_id),
            );
        };
        if params.path.is_empty() {
            return encode_error(id, "path_required", "open needs a path");
        }
        let caller_cwd = self.tool_folder_for_pane(caller_ws, caller);
        let path = crate::tools::absolute_path(Path::new(&params.path), &caller_cwd);
        let mut tool = match self.tool_for_open(&params, path) {
            Ok(tool) => tool,
            Err((code, message)) => return encode_error(id, code, message),
        };
        tool.opened_by = Some(caller);
        tool.open_seq = NEXT_OPEN_SEQ.fetch_add(1, Ordering::Relaxed);
        let program = program_name(tool.kind).to_string();
        let argv = tool.argv.clone();
        let cwd = crate::tools::tool_cwd(&tool.path).unwrap_or(caller_cwd);

        let remembered = self.remembered_tool_pane(caller);
        let outcome = match remembered {
            None => self
                .split_tool_pane(
                    caller_ws,
                    caller,
                    Direction::Horizontal,
                    SplitRoom {
                        ratio: OPEN_SPLIT_CALLER_RATIO,
                        target: Some(TOOL_MIN_WIDTH),
                        new_pane: OPENED_MIN_WIDTH,
                    },
                    tool,
                    cwd,
                    true,
                )
                .map(|pane_id| (caller_ws, pane_id, ToolOpenPlacement::Split)),
            Some((ws_idx, pane_id, true)) => self
                .respawn_tool_pane(ws_idx, pane_id, tool, cwd)
                .map(|()| (ws_idx, pane_id, ToolOpenPlacement::Reused)),
            Some((ws_idx, pane_id, false)) => self
                .open_tool_tab_beside(ws_idx, pane_id, tool, cwd)
                .map(|pane_id| (ws_idx, pane_id, ToolOpenPlacement::NewTab)),
        };
        match outcome {
            Ok((ws_idx, pane_id, placement)) => {
                let pane = self.pane_info(ws_idx, pane_id).unwrap();
                encode_success(
                    id,
                    ResponseResult::ToolOpened {
                        open: ToolOpenResult {
                            pane,
                            placement,
                            program,
                            argv,
                        },
                    },
                )
            }
            Err((code, message)) => encode_error(id, code, message),
        }
    }

    pub(super) fn handle_tool_state(&mut self, id: String, params: ToolStateParams) -> String {
        let Some((ws_idx, pane_id)) = self.parse_pane_id(&params.pane_id) else {
            return encode_error(
                id,
                "pane_not_found",
                format!("pane {} not found", params.pane_id),
            );
        };
        let Some(tool) = self
            .state
            .terminal_id_for_pane(ws_idx, pane_id)
            .and_then(|terminal_id| self.state.terminals.get_mut(&terminal_id))
            .and_then(|terminal| terminal.tool.as_mut())
        else {
            // A tool started by hand in a shell pane (`liska edit x`) also
            // reports its state. There is no tool pane to mark, and nothing
            // will ever try to replace that pane, so this is not an error.
            return encode_success(id, ResponseResult::Ok {});
        };
        if tool.dirty != params.dirty {
            tool.dirty = params.dirty;
            self.render_dirty.request_generic();
            self.render_notify.notify_one();
        }
        encode_success(id, ResponseResult::Ok {})
    }

    /// The folder tools opened from this pane start in: the pane's current
    /// folder, mapped to `\\wsl$\...` for a WSL pane on Windows (SPEC 6.4).
    fn tool_folder_for_pane(&self, ws_idx: usize, pane_id: PaneId) -> PathBuf {
        let cwd = self
            .launch_cwd_for_pane_in_workspace(ws_idx, pane_id)
            .unwrap_or_else(|| self.resolve_new_terminal_cwd(None));
        let terminal_id = self.state.terminal_id_for_pane(ws_idx, pane_id);
        let command = terminal_id
            .as_ref()
            .and_then(|terminal_id| self.state.terminals.get(terminal_id))
            .and_then(pane_command)
            .or_else(|| crate::tools::split_command(&self.state.default_shell).ok());
        let pid = terminal_id
            .and_then(|terminal_id| self.terminal_runtimes.get(&terminal_id))
            .and_then(|runtime| runtime.child_pid());
        crate::tools::wsl::tool_path_for_pane(command.as_deref(), pid, cwd)
    }

    fn builtin_tool_pane(&self, request: BuiltinTool) -> Result<ToolPane, ToolError> {
        let binary = crate::tools::resolve_tools_binary(&self.state.tools.path)
            .map_err(|message| ("tools_not_found", message))?;
        let mut argv = vec![binary.to_string_lossy().into_owned()];
        argv.extend(request.args());
        Ok(ToolPane {
            kind: request.kind,
            argv,
            path: request.path.unwrap_or_default(),
            opened_by: None,
            open_seq: 0,
            dirty: false,
        })
    }

    /// Which program `tool.open` runs (SPEC 6.3 "Which editor").
    fn tool_for_open(&self, params: &ToolOpenParams, path: PathBuf) -> Result<ToolPane, ToolError> {
        let builtin = |kind| BuiltinTool {
            kind,
            path: Some(path.clone()),
            line: params.line,
            staged: params.staged,
        };
        match params.kind {
            ToolOpenKind::Preview => self.builtin_tool_pane(builtin(ToolKind::View)),
            ToolOpenKind::Diff => self.builtin_tool_pane(builtin(ToolKind::Diff)),
            ToolOpenKind::Edit => {
                let external = crate::tools::external_editor_from_env(&self.state.tools.editor)
                    .map_err(|message| ("editor_invalid", message))?;
                match external {
                    None => self.builtin_tool_pane(builtin(ToolKind::Edit)),
                    Some(mut argv) => {
                        // The path is absolute, so it cannot be read as an
                        // option; `--line` is not passed because editors
                        // disagree on how a line is given.
                        argv.push(path.to_string_lossy().into_owned());
                        Ok(ToolPane {
                            kind: ToolKind::ExternalEditor,
                            argv,
                            path,
                            opened_by: None,
                            open_seq: 0,
                            dirty: false,
                        })
                    }
                }
            }
        }
    }

    /// The pane `caller` opened last that still exists, and whether its
    /// program may be replaced. Panes the caller did not open never match.
    fn remembered_tool_pane(&self, caller: PaneId) -> Option<(usize, PaneId, bool)> {
        let mut best: Option<(u64, usize, PaneId, bool)> = None;
        for (ws_idx, ws) in self.state.workspaces.iter().enumerate() {
            for tab in &ws.tabs {
                for (pane_id, pane) in &tab.panes {
                    let Some(tool) = self
                        .state
                        .terminals
                        .get(&pane.attached_terminal_id)
                        .and_then(|terminal| terminal.tool.as_ref())
                    else {
                        continue;
                    };
                    if tool.opened_by != Some(caller) || *pane_id == caller {
                        continue;
                    }
                    if best.is_none_or(|(seq, ..)| tool.open_seq > seq) {
                        best = Some((tool.open_seq, ws_idx, *pane_id, tool.replaceable()));
                    }
                }
            }
        }
        best.map(|(_, ws_idx, pane_id, replaceable)| (ws_idx, pane_id, replaceable))
    }

    #[allow(clippy::too_many_arguments)]
    fn split_tool_pane(
        &mut self,
        ws_idx: usize,
        target: PaneId,
        direction: Direction,
        room: SplitRoom,
        tool: ToolPane,
        cwd: PathBuf,
        focus: bool,
    ) -> Result<PaneId, ToolError> {
        let ratio = room.ratio;
        let (rows, cols) = self
            .state
            .new_pane_size(crate::ui::NewPanePlacement::Split {
                ws_idx,
                target,
                direction,
                ratio,
            });
        let scrollback_limit_bytes = self.state.pane_scrollback_limit_bytes;
        let host_terminal_theme = self.state.host_terminal_theme;
        let host_terminal_appearance = self.pane_host_terminal_appearance();
        let previous_focus = self.state.current_pane_focus_target();
        let Some(ws) = self.state.workspaces.get_mut(ws_idx) else {
            return Err(("pane_not_found", "pane not found".into()));
        };
        let (tab_idx, mut new_pane) = match ws.split_pane_argv_command_with_ratio(
            target,
            direction,
            ratio,
            rows,
            cols,
            Some(cwd),
            &tool.argv,
            Vec::new(),
            scrollback_limit_bytes,
            host_terminal_theme,
            host_terminal_appearance,
            focus,
        ) {
            Some(Ok(result)) => result,
            Some(Err(err)) => return Err(("tool_start_failed", spawn_error(&tool, &err))),
            None => return Err(("pane_not_found", "pane not found".into())),
        };
        let pane_id = new_pane.pane_id;
        new_pane.terminal.tool = Some(tool);
        if focus {
            self.state.switch_workspace_tab(ws_idx, tab_idx);
            self.state
                .record_pane_focus_change(previous_focus, ws_idx, pane_id);
            self.state.mode = crate::app::Mode::Terminal;
        }
        self.terminal_runtimes
            .insert(new_pane.terminal.id.clone(), new_pane.runtime);
        self.state.remove_alias_shadowed_by_new_pane(pane_id);
        self.state
            .terminals
            .insert(new_pane.terminal.id.clone(), new_pane.terminal);
        if direction == Direction::Horizontal {
            let mut wanted = vec![(pane_id, room.new_pane)];
            wanted.extend(room.target.map(|width| (target, width)));
            let area = self.state.view.terminal_area;
            if let Some(tab) = self.state.workspaces[ws_idx].tabs.get_mut(tab_idx) {
                tab.layout.make_room(&wanted, NEIGHBOUR_WIDTH, area);
            }
        }
        self.schedule_session_save();
        if let Some(pane) = self.pane_info(ws_idx, pane_id) {
            self.emit_event(EventEnvelope {
                event: EventKind::PaneCreated,
                data: EventData::PaneCreated { pane },
            });
        }
        self.emit_layout_updated_event(ws_idx, tab_idx);
        Ok(pane_id)
    }

    /// Reuses a tool pane: starts the new command in the same pane (same
    /// pane id, layout position and size), then ends the old tool process.
    fn respawn_tool_pane(
        &mut self,
        ws_idx: usize,
        pane_id: PaneId,
        tool: ToolPane,
        cwd: PathBuf,
    ) -> Result<(), ToolError> {
        let not_found = || ("pane_not_found", "remembered pane disappeared".to_string());
        let terminal_id = self
            .state
            .terminal_id_for_pane(ws_idx, pane_id)
            .ok_or_else(not_found)?;
        let (rows, cols) = self
            .terminal_runtimes
            .get(&terminal_id)
            .map(|runtime| runtime.current_size())
            .unwrap_or_else(|| {
                self.state
                    .new_pane_size(crate::ui::NewPanePlacement::Existing {
                        ws_idx,
                        pane: pane_id,
                    })
            });
        let launch_env = self
            .pane_launch_env(ws_idx, pane_id, Vec::new())
            .ok_or_else(not_found)?;
        // Start the new program first: if it cannot start, the old tool
        // keeps running and the pane is left as it was.
        let runtime = crate::terminal::TerminalRuntime::spawn_argv_command(
            pane_id,
            rows,
            cols,
            cwd.clone(),
            &tool.argv,
            &launch_env,
            crate::pane::AgentDetection::Enabled,
            self.state.pane_scrollback_limit_bytes,
            self.state.host_terminal_theme,
            self.pane_host_terminal_appearance(),
            self.event_tx.clone(),
            self.render_notify.clone(),
            self.render_dirty.clone(),
        )
        .map_err(|err| ("tool_start_failed", spawn_error(&tool, &err)))?;
        if let Some(old) = self.terminal_runtimes.remove(&terminal_id) {
            // The old program's exit is reported for this same pane id. It
            // must not close the pane, so it is counted as expected, exactly
            // as worktree removal does when it restarts a pane's program.
            *self
                .pending_worktree_remove_runtime_exits
                .entry(pane_id)
                .or_default() += 1;
            old.shutdown();
        }
        self.terminal_runtimes.insert(terminal_id.clone(), runtime);
        if let Some(terminal) = self.state.terminals.get_mut(&terminal_id) {
            terminal.clear_agent_runtime_identity_after_respawn();
            terminal.cwd = cwd;
            terminal.launch_argv = Some(tool.argv.clone());
            terminal.tool = Some(tool);
        }
        self.state.focus_pane_in_workspace(ws_idx, pane_id);
        self.state.mode = crate::app::Mode::Terminal;
        self.schedule_session_save();
        self.emit_pane_updated(ws_idx, pane_id);
        self.render_dirty.request_generic();
        self.render_notify.notify_one();
        Ok(())
    }

    /// Opens the tool in a new tab placed directly after the tab that holds
    /// `beside` (SPEC 6.3: "a new tab beside it") and focuses it.
    fn open_tool_tab_beside(
        &mut self,
        ws_idx: usize,
        beside: PaneId,
        tool: ToolPane,
        cwd: PathBuf,
    ) -> Result<PaneId, ToolError> {
        let (rows, cols) = self.state.new_pane_size(crate::ui::NewPanePlacement::Alone);
        let scrollback_limit_bytes = self.state.pane_scrollback_limit_bytes;
        let host_terminal_theme = self.state.host_terminal_theme;
        let host_terminal_appearance = self.pane_host_terminal_appearance();
        let previous_focus = self.state.current_pane_focus_target();
        let Some(ws) = self.state.workspaces.get_mut(ws_idx) else {
            return Err(("pane_not_found", "workspace disappeared".into()));
        };
        let beside_tab = ws.find_tab_index_for_pane(beside);
        let (tab_idx, mut terminal, runtime) = ws
            .create_tab_argv_command(
                rows,
                cols,
                cwd,
                &tool.argv,
                Vec::new(),
                scrollback_limit_bytes,
                host_terminal_theme,
                host_terminal_appearance,
            )
            .map_err(|err| ("tool_start_failed", spawn_error(&tool, &err)))?;
        let pane_id = ws.tabs[tab_idx].root_pane;
        terminal.tool = Some(tool);
        self.terminal_runtimes.insert(terminal.id.clone(), runtime);
        self.state.terminals.insert(terminal.id.clone(), terminal);
        self.state.remove_alias_shadowed_by_new_pane(pane_id);
        self.emit_tab_created_events(ws_idx, tab_idx);

        let mut final_idx = tab_idx;
        if let Some(beside_tab) = beside_tab {
            let insert_index = beside_tab + 1;
            if insert_index != tab_idx
                && self.state.workspaces[ws_idx].move_tab(tab_idx, insert_index)
            {
                final_idx = insert_index;
                if let Some(tab_id) = self.public_tab_id(ws_idx, final_idx) {
                    let tabs = self.tab_list_info(ws_idx);
                    self.emit_event(EventEnvelope {
                        event: EventKind::TabMoved,
                        data: EventData::TabMoved {
                            tab_id,
                            workspace_id: self.public_workspace_id(ws_idx),
                            insert_index,
                            tabs,
                        },
                    });
                }
            }
        }
        self.state.switch_workspace_tab(ws_idx, final_idx);
        self.state
            .record_pane_focus_change(previous_focus, ws_idx, pane_id);
        self.state.mode = crate::app::Mode::Terminal;
        self.schedule_session_save();
        Ok(pane_id)
    }
}

fn spawn_error(tool: &ToolPane, err: &std::io::Error) -> String {
    format!(
        "could not start {}: {err}",
        tool.argv.first().map(String::as_str).unwrap_or("tool")
    )
}

// The tests drive a shell-script stand-in for liska-tools.
#[cfg(all(test, unix))]
#[path = "tools_tests.rs"]
mod tests;
/// What a pane was started with: an explicit command, or its shell profile.
fn pane_command(terminal: &crate::terminal::TerminalState) -> Option<Vec<String>> {
    terminal.launch_argv.clone().or_else(|| {
        let profile = terminal.shell_profile.as_ref()?;
        let mut argv = vec![profile.command.clone()];
        argv.extend(profile.args.iter().cloned());
        Some(argv)
    })
}
