//! The sidebar: one framed card per workspace with its agents inside
//! (SPEC 6.7), and its narrow form with one mark per agent.
//!
//! The cards are drawn on a canvas as high as all of them together, and the
//! part scrolled into view is copied to the screen: a card with many agents
//! can be higher than the sidebar itself.

use super::agent_sidebar::{agent_row, render_agent_row, sidebar_status_text, AgentRow};
use super::render::{display_width, ordered_agent_pane_ids, put_text, sidebar, ShellRenderState};
use super::*;
use crate::api::schema::AgentStatus;
use crate::ui::frame::{draw_frame, frame_text};
use crate::ui::truncate_end;
use ratatui::{
    text::Line,
    widgets::{Paragraph, Widget},
};

/// How far the cards of a repository's worktrees stand in from its own.
const CHILD_INDENT: u16 = 2;

/// What the sidebar scrolls to when it is drawn next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CardTarget {
    Workspace(String),
    Agent(String),
}

struct Card<'a> {
    workspace: &'a ClientShellWorkspace,
    indented: bool,
    /// The most urgent state in it, including worktrees folded into it.
    status: AgentStatus,
    /// The key of its group and whether that is folded, when it has worktrees.
    fold: Option<(String, bool)>,
    /// `[ui.sidebar.spaces] rows`, when they were changed in the config.
    rows: Vec<Vec<crate::ui::ResolvedToken>>,
    agents: Vec<AgentRow>,
}

impl Card<'_> {
    fn indent(&self) -> u16 {
        u16::from(self.indented) * CHILD_INDENT
    }

    /// The rows of each agent, from the top of the card, in a card this wide.
    fn agent_spans(&self, width: u16, gap: u16) -> Vec<(u16, u16)> {
        let mut top = 1 + self.rows.len() as u16;
        self.agents
            .iter()
            .map(|agent| {
                let height = agent_height(agent, width.saturating_sub(2));
                let span = (top, height);
                top = top.saturating_add(height).saturating_add(gap);
                span
            })
            .collect()
    }

    fn height(&self, width: u16, gap: u16) -> u16 {
        self.agent_spans(width, gap)
            .last()
            .map_or(1 + self.rows.len() as u16, |(top, height)| top + height)
            + 1
    }
}

/// Whether an agent's state fits beside its name.
fn state_fits_beside(agent: &AgentRow, width: u16) -> bool {
    // A space, the mark, a space; one space between; one at the end.
    display_width(&agent.name) + display_width(&agent.state) + 5 <= width
}

fn agent_height(agent: &AgentRow, width: u16) -> u16 {
    if agent.custom {
        (agent.rows.len() as u16).max(1)
    } else {
        1 + u16::from(agent.detail.is_some() || !state_fits_beside(agent, width))
    }
}

fn workspace_cards<'a>(
    snapshot: &'a ClientShellSnapshot,
    config: &ClientShellConfig,
    collapsed_groups: &HashSet<String>,
) -> Vec<Card<'a>> {
    let order = ordered_agent_pane_ids(snapshot, config.agent_panel_sort);
    let custom_rows = config.spaces.rows != SpacesSidebarConfig::default().rows;
    sidebar::workspace_entries(snapshot, collapsed_groups)
        .into_iter()
        .filter_map(|entry| {
            let workspace = snapshot.workspaces.get(entry.index)?;
            let status = sidebar::displayed_workspace_status(snapshot, workspace, collapsed_groups);
            Some(Card {
                workspace,
                indented: entry.indented,
                status,
                fold: sidebar::parent_group_key(snapshot, entry.index).map(|key| {
                    let folded = collapsed_groups.contains(&key);
                    (key, folded)
                }),
                rows: if custom_rows {
                    sidebar::workspace_rows(workspace, status, entry.indented, &config.spaces)
                } else {
                    Vec::new()
                },
                agents: order
                    .iter()
                    .filter(|pane_id| {
                        snapshot.agents.iter().any(|agent| {
                            agent.pane_id == **pane_id
                                && agent.workspace_id == workspace.workspace_id
                        })
                    })
                    .filter_map(|pane_id| agent_row(snapshot, pane_id, config, None))
                    .collect(),
            })
        })
        .collect()
}

/// The first row of every card and the height of all of them.
fn card_tops(cards: &[Card<'_>], width: u16, config: &ClientShellConfig) -> (Vec<u16>, u16) {
    let mut y = 0u16;
    let tops = cards
        .iter()
        .enumerate()
        .map(|(index, card)| {
            let top = y;
            let gap = match cards.get(index + 1) {
                Some(next) if !next.indented => config.spaces.row_gap,
                _ => 0,
            };
            y = y
                .saturating_add(
                    card.height(width.saturating_sub(card.indent()), config.agents.row_gap),
                )
                .saturating_add(gap);
            top
        })
        .collect();
    (tops, y)
}

pub(super) fn render_sidebar(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    state: &mut ShellRenderState<'_>,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    buffer.set_style(area, Style::default().bg(palette.sidebar_bg));
    if area.is_empty() {
        return;
    }
    hits.sidebar_divider = Rect::new(area.right() - 1, area.y, 1, area.height);
    render_top_line(buffer, area, snapshot, config, hits);
    render_bottom_line(buffer, area, snapshot, config, hits);

    let body = Rect::new(
        area.x,
        area.y.saturating_add(1),
        area.width,
        area.height.saturating_sub(2),
    );
    hits.workspace_body = body;
    let cards = workspace_cards(snapshot, config, state.collapsed_groups);
    let (mut tops, mut total) = card_tops(&cards, body.width, config);
    let show_scrollbar = total > body.height && body.width > 8;
    let mut width = body.width;
    if show_scrollbar {
        // The last column resizes the sidebar, so the scrollbar stands left of it.
        width -= 2;
        (tops, total) = card_tops(&cards, width, config);
    }
    if body.is_empty() || cards.is_empty() {
        return;
    }

    let max_scroll = total.saturating_sub(body.height);
    let mut scroll = u16::try_from(*state.workspace_scroll)
        .unwrap_or(u16::MAX)
        .min(max_scroll);
    if let Some((top, bottom)) = rows_to_reveal(&cards, &tops, width, config, state) {
        if top < scroll {
            scroll = top;
        } else if bottom > scroll.saturating_add(body.height) {
            scroll = bottom.saturating_sub(body.height).min(top);
        }
    }
    *state.workspace_scroll = scroll.into();
    let metrics = crate::pane::ScrollMetrics {
        offset_from_bottom: (max_scroll - scroll).into(),
        max_offset_from_bottom: max_scroll.into(),
        viewport_rows: body.height.into(),
    };
    hits.workspace_max_scroll = max_scroll.into();
    hits.workspace_scroll_metrics = Some(metrics);

    let mut canvas = Buffer::empty(Rect::new(0, 0, width, total));
    canvas.set_style(canvas.area, Style::default().bg(palette.sidebar_bg));
    let on_screen = |rect: Rect| {
        let top = rect.y.max(scroll);
        let bottom = rect.bottom().min(scroll.saturating_add(body.height));
        (top < bottom).then(|| {
            Rect::new(
                body.x + rect.x,
                body.y + top - scroll,
                rect.width,
                bottom - top,
            )
        })
    };
    for (card, top) in cards.iter().zip(&tops) {
        let card_width = width.saturating_sub(card.indent());
        let rect = Rect::new(
            card.indent(),
            *top,
            card_width,
            card.height(card_width, config.agents.row_gap),
        );
        let selected = state.selected_workspace_id.is_some_and(|target| {
            target.matches(state.active_endpoint_id, &card.workspace.workspace_id)
        });
        let dragged = state.dragged_workspace_id == Some(card.workspace.workspace_id.as_str());
        let drawn = render_card(&mut canvas, rect, card, config, selected, dragged);
        let Some(rect) = on_screen(rect) else {
            continue;
        };
        hits.workspaces.push(WorkspaceHit {
            rect,
            endpoint_id: ClientEndpointId::Local,
            workspace_id: card.workspace.workspace_id.clone(),
            indented: card.indented,
            group_toggle: drawn
                .fold
                .and_then(on_screen)
                .zip(card.fold.as_ref().map(|(key, _)| key.clone())),
        });
        hits.agents.extend(
            card.agents
                .iter()
                .zip(drawn.agents)
                .filter_map(|(agent, rect)| Some((on_screen(rect)?, agent.pane_id.clone()))),
        );
    }
    for y in 0..body.height.min(total - scroll) {
        for x in 0..width {
            buffer[(body.x + x, body.y + y)] = canvas[(x, scroll + y)].clone();
        }
    }

    if show_scrollbar {
        let track = Rect::new(body.right() - 2, body.y, 1, body.height);
        hits.workspace_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, palette);
    }
    if let Some(row) = state.workspace_drop_indicator_row {
        put_text(
            buffer,
            body.x,
            // Above the first card it takes the place of the top line.
            row.clamp(area.y, body.bottom() - 1),
            width,
            &"━".repeat(width.into()),
            Style::default().fg(palette.accent),
        );
    }
}

/// The rows something asked to see: an agent, the workspace chosen in navigate
/// mode, or the one that has just become active.
fn rows_to_reveal(
    cards: &[Card<'_>],
    tops: &[u16],
    width: u16,
    config: &ClientShellConfig,
    state: &mut ShellRenderState<'_>,
) -> Option<(u16, u16)> {
    let target = state.reveal_card.take();
    let focused = std::mem::take(state.reveal_focused_workspace);
    let navigation = std::mem::take(state.reveal_navigation_workspace);
    let gap = config.agents.row_gap;
    let whole = |index: usize| {
        let card = &cards[index];
        let height = card.height(width.saturating_sub(card.indent()), gap);
        (tops[index], tops[index].saturating_add(height))
    };
    let card_of = |found: &dyn Fn(&Card<'_>) -> bool| cards.iter().position(found).map(whole);
    match target {
        Some(CardTarget::Agent(pane_id)) => cards.iter().enumerate().find_map(|(index, card)| {
            let agent = card
                .agents
                .iter()
                .position(|agent| agent.pane_id == pane_id)?;
            let (top, height) = card.agent_spans(width.saturating_sub(card.indent()), gap)[agent];
            // With the name of the workspace, when the agent is the first in it.
            let from = if agent == 0 { 0 } else { top };
            Some((tops[index] + from, tops[index] + top + height + 1))
        }),
        Some(CardTarget::Workspace(id)) => card_of(&|card| card.workspace.workspace_id == id),
        None => None,
    }
    .or_else(|| {
        let selected = state.selected_workspace_id.filter(|_| navigation)?;
        card_of(&|card| selected.matches(state.active_endpoint_id, &card.workspace.workspace_id))
    })
    .or_else(|| {
        focused
            .then(|| card_of(&|card| card.workspace.focused))
            .flatten()
    })
}

struct DrawnCard {
    agents: Vec<Rect>,
    fold: Option<Rect>,
}

fn render_card(
    buffer: &mut Buffer,
    area: Rect,
    card: &Card<'_>,
    config: &ClientShellConfig,
    selected: bool,
    dragged: bool,
) -> DrawnCard {
    let palette = &config.palette;
    let workspace = card.workspace;
    let line = if card.status == AgentStatus::Blocked {
        palette.red
    } else if workspace.focused || selected {
        palette.accent
    } else {
        palette.border
    };
    draw_frame(buffer, area, Style::default().fg(line));
    // Bold as well as orange: the active card is told apart without colours too.
    let name_style = if workspace.focused {
        Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(palette.subtext0)
    };

    // The name, after the mark that folds its worktrees.
    let mark = match card.fold {
        Some((_, true)) => "▸ ",
        Some((_, false)) => "▾ ",
        None => "",
    };
    let label = sidebar::workspace_label(workspace, card.indented);
    let room = area.width.saturating_sub(6 + display_width(mark));
    let name = format!("{mark}{}", truncate_end(label, room.into()));
    let drawn_name = frame_text(buffer, area, area.y, &name, false, name_style);
    let fold = card
        .fold
        .as_ref()
        .filter(|_| !drawn_name.is_empty())
        .map(|_| {
            let mark = Rect::new(drawn_name.x, area.y, 1, 1);
            buffer.set_style(mark, Style::default().fg(palette.accent));
            Rect { width: 2, ..mark }
        });

    // Its branch: beside the name, or in the bottom line when there is no room.
    let bottom = area.bottom().saturating_sub(1);
    let branch = if card.rows.is_empty() {
        branch_text(workspace, card.indented)
    } else {
        String::new()
    };
    let beside = display_width(&name) + display_width(&branch) + 9 <= area.width;
    let branch_style = Style::default().fg(if workspace.focused {
        palette.mauve
    } else {
        palette.overlay0
    });
    if beside {
        frame_text(buffer, area, area.y, &branch, true, branch_style);
    }

    // A state that none of the agents shown here explains: say it.
    let mut left = 0;
    let urgent = !matches!(card.status, AgentStatus::Idle | AgentStatus::Unknown);
    if urgent && !card.agents.iter().any(|agent| agent.status == card.status) {
        let text = format!(
            "{} {}",
            status_icon(card.status, config.status_indicators),
            sidebar_status_text(card.status)
        );
        let style = Style::default().fg(status_color(card.status, palette));
        left = frame_text(buffer, area, bottom, &text, false, style).width;
    }
    if !beside {
        let room = area
            .width
            .saturating_sub(6 + left + u16::from(left > 0) * 3);
        if room > 3 {
            let branch = truncate_end(&branch, room.into());
            frame_text(buffer, area, bottom, &branch, true, branch_style);
        }
    }

    let inner = Rect::new(
        area.x + 1,
        area.y + 1,
        area.width.saturating_sub(2),
        area.height.saturating_sub(2),
    );
    for (index, row) in card.rows.iter().enumerate() {
        let spans = crate::ui::resolved_token_spans(
            row,
            (
                status_icon(card.status, config.status_indicators),
                Style::default().fg(status_color(card.status, palette)),
            ),
            Style::default().fg(status_color(card.status, palette)),
            name_style,
            branch_style,
            Style::default().fg(palette.overlay1),
            palette,
            inner.width.saturating_sub(2).into(),
        );
        Paragraph::new(Line::from(spans)).render(
            Rect::new(
                inner.x + 1,
                inner.y + index as u16,
                inner.width.saturating_sub(2),
                1,
            ),
            buffer,
        );
    }
    let agents = card
        .agent_spans(area.width, config.agents.row_gap)
        .into_iter()
        .zip(&card.agents)
        .map(|((top, height), agent)| {
            let rect = Rect::new(inner.x, area.y + top, inner.width, height);
            if agent.custom {
                render_agent_row(buffer, rect, agent, config);
            } else {
                render_agent(buffer, rect, agent, config);
            }
            rect
        })
        .collect();

    if selected {
        let background = sidebar::workspace_selection_background(palette);
        buffer.set_style(area, Style::default().bg(background));
    } else if dragged {
        buffer.set_style(area, Style::default().bg(palette.surface1));
    }
    DrawnCard { agents, fold }
}

fn branch_text(workspace: &ClientShellWorkspace, indented: bool) -> String {
    // A worktree without a name of its own is called by its branch already.
    let branch = workspace
        .branch
        .clone()
        .filter(|_| !indented || workspace.custom_label);
    let (ahead, behind) = workspace.git_ahead_behind.unwrap_or_default();
    branch
        .into_iter()
        .chain((ahead > 0).then(|| format!("↑{ahead}")))
        .chain((behind > 0).then(|| format!("↓{behind}")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The agent's name and what it does, and below them what tells it apart.
fn render_agent(buffer: &mut Buffer, area: Rect, agent: &AgentRow, config: &ClientShellConfig) {
    let palette = &config.palette;
    if agent.focused {
        buffer.set_style(area, Style::default().bg(palette.active_row_bg));
    }
    let state_style = Style::default().fg(status_color(agent.status, palette));
    let muted = Style::default().fg(palette.overlay0);
    let name_style = if agent.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(palette.subtext0)
    };
    let x = area.x + 3;
    let room = area.width.saturating_sub(4);
    let icon = status_icon(agent.status, config.status_indicators);
    put_text(buffer, area.x + 1, area.y, 1, icon, state_style);
    let name = truncate_end(&agent.name, room.into());
    put_text(buffer, x, area.y, room, &name, name_style);

    let detail = agent.detail.as_deref().unwrap_or_default();
    if state_fits_beside(agent, area.width) {
        let width = display_width(&agent.state);
        let right = area.right() - 1 - width;
        put_text(buffer, right, area.y, width, &agent.state, state_style);
        if !detail.is_empty() {
            let detail = truncate_end(detail, room.into());
            put_text(buffer, x, area.y + 1, room, &detail, muted);
        }
        return;
    }
    let state = truncate_end(&agent.state, room.into());
    put_text(buffer, x, area.y + 1, room, &state, state_style);
    let used = display_width(&state) + 3;
    if !detail.is_empty() && used + 3 < room {
        let detail = truncate_end(&format!(" · {detail}"), (room - used + 3).into());
        put_text(buffer, x + used - 3, area.y + 1, room, &detail, muted);
    }
}

/// The agents that need the user, the next one after the focused pane first.
fn waiting_agents(snapshot: &ClientShellSnapshot) -> Vec<&crate::protocol::ClientShellAgent> {
    let mut waiting = snapshot
        .agents
        .iter()
        .filter(|agent| agent.agent_status == AgentStatus::Blocked)
        .collect::<Vec<_>>();
    if let Some(here) = waiting
        .iter()
        .position(|agent| Some(&agent.pane_id) == snapshot.focused_pane_id.as_ref())
    {
        waiting.rotate_left(here + 1);
    }
    waiting
}

/// What the list shows, and how many agents wait for the user in all of it,
/// scrolled into view or not.
fn render_top_line(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    let mut room = area.width.saturating_sub(2);
    let waiting = waiting_agents(snapshot);
    if let Some(first) = waiting.first() {
        let text = format!(
            "{} {} {}",
            status_icon(AgentStatus::Blocked, config.status_indicators),
            waiting.len(),
            if waiting.len() == 1 {
                "needs you"
            } else {
                "need you"
            }
        );
        let width = display_width(&text).min(room);
        let x = area.right() - 1 - width;
        let style = Style::default()
            .fg(palette.red)
            .add_modifier(Modifier::BOLD);
        put_text(buffer, x, area.y, width, &text, style);
        if config.mouse_capture {
            hits.waiting_agent = Some((Rect::new(x, area.y, width, 1), first.pane_id.clone()));
        }
        room = room.saturating_sub(width + 1);
    }
    let (title, color) = match snapshot.agent_view_label.as_deref() {
        Some(label) => (label, palette.accent),
        None => ("workspaces", palette.overlay1),
    };
    if display_width(title) <= room || snapshot.agent_view_label.is_some() {
        let style = Style::default().fg(color).add_modifier(Modifier::BOLD);
        let title = truncate_end(title, room.into());
        put_text(buffer, area.x + 1, area.y, room, &title, style);
    }
}

fn render_bottom_line(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    if area.height < 2 || area.width < 12 {
        return;
    }
    let palette = &config.palette;
    let muted = Style::default().fg(palette.overlay0);
    let y = area.bottom() - 1;
    let toggle = area.right() - 3;
    put_text(buffer, toggle, y, 1, "«", muted);
    hits.sidebar_toggle = Rect::new(toggle - 1, y, 3, 1);
    if !config.mouse_capture {
        return;
    }
    put_text(buffer, area.x + 1, y, 5, "+ new", muted);
    hits.new_workspace = Rect::new(area.x, y, 7, 1);
    let news = super::global_menu::global_menu_attention(snapshot);
    let label = if news { "● menu" } else { "menu" };
    let width = display_width(label);
    let x = toggle - 2 - width;
    put_text(buffer, x, y, width, label, muted);
    if news {
        let style = Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD);
        put_text(buffer, x, y, 1, "●", style);
    }
    hits.global_launcher = Rect::new(x - 1, y, width + 2, 1);
}

/// The narrow sidebar: every workspace's number, and a mark for each agent in
/// it beside and below the number.
pub(super) fn render_collapsed_sidebar(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    selected_workspace_id: Option<&str>,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    super::render::render_sidebar_background(buffer, area, palette);
    let content = Rect::new(
        area.x,
        area.y,
        area.width.saturating_sub(1),
        area.height.saturating_sub(1),
    );
    if content.is_empty() {
        return;
    }
    let order = ordered_agent_pane_ids(snapshot, config.agent_panel_sort);
    let mut y = content.y;
    for (index, workspace) in snapshot.workspaces.iter().enumerate() {
        if y >= content.bottom() {
            break;
        }
        let agents = order
            .iter()
            .filter_map(|id| snapshot.agents.iter().find(|agent| &agent.pane_id == id))
            .filter(|agent| agent.workspace_id == workspace.workspace_id)
            .collect::<Vec<_>>();
        let height = (agents.len().max(1) as u16).min(content.bottom() - y);
        let rect = Rect::new(content.x, y, content.width, height);
        let selected = selected_workspace_id == Some(workspace.workspace_id.as_str());
        if selected {
            let background = sidebar::workspace_selection_background(palette);
            buffer.set_style(rect, Style::default().bg(background));
        } else if workspace.focused {
            let background =
                sidebar::workspace_active_background(palette, selected_workspace_id.is_some());
            buffer.set_style(rect, Style::default().bg(background));
        }
        let number = Style::default().fg(if workspace.agent_status == AgentStatus::Blocked {
            palette.red
        } else if workspace.focused {
            palette.accent
        } else {
            palette.overlay0
        });
        put_text(
            buffer,
            rect.x,
            y,
            rect.width.min(2),
            &format!("{:<2}", index + 1),
            number.add_modifier(if workspace.focused {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        );
        hits.workspaces.push(WorkspaceHit {
            rect,
            endpoint_id: ClientEndpointId::Local,
            workspace_id: workspace.workspace_id.clone(),
            indented: false,
            group_toggle: None,
        });
        for (row, agent) in agents.iter().take(height.into()).enumerate() {
            let y = y + row as u16;
            put_text(
                buffer,
                rect.x + 2,
                y,
                rect.width.saturating_sub(2),
                status_icon(agent.agent_status, config.status_indicators),
                Style::default().fg(status_color(agent.agent_status, palette)),
            );
            // Beside the number only the mark is the agent's.
            let x = if row == 0 { rect.x + 2 } else { rect.x };
            hits.agents.push((
                Rect::new(x, y, rect.right().saturating_sub(x), 1),
                agent.pane_id.clone(),
            ));
        }
        y += height;
    }

    let waiting = !waiting_agents(snapshot).is_empty();
    hits.sidebar_toggle = Rect::new(content.x + content.width / 2, area.bottom() - 1, 1, 1);
    put_text(
        buffer,
        hits.sidebar_toggle.x,
        hits.sidebar_toggle.y,
        1,
        "»",
        if waiting || super::global_menu::global_menu_attention(snapshot) {
            Style::default()
                .fg(if waiting { palette.red } else { palette.accent })
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.overlay0)
        },
    );
}
