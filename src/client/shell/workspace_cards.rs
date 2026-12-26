//! The sidebar: one framed card per workspace with the tree of its tabs and
//! panes (SPEC 6.7), and its narrow form with one mark per agent.
//!
//! The cards are drawn on a canvas as high as all of them together, and the
//! part scrolled into view is copied to the screen: a card with many panes
//! can be higher than the sidebar itself.

use super::agent_sidebar::{agent_row, render_agent_row, AgentRow};
use super::render::{display_width, ordered_agent_pane_ids, put_text, sidebar, ShellRenderState};
use super::*;
use crate::api::schema::AgentStatus;
use crate::protocol::{ClientShellPane, ClientShellTab};
use crate::ui::frame::{draw_frame, frame_text};
use crate::ui::truncate_end;
use ratatui::{
    text::Line,
    widgets::{Paragraph, Widget},
};

/// How far the cards of a repository's worktrees stand in from its own.
const CHILD_INDENT: u16 = 2;

/// What a line of the sidebar leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CardTarget {
    Workspace(String),
    Tab(String),
    Pane(String),
}

/// Cards opened (`true`) or folded by hand, by workspace. The others follow
/// the focus: the active workspace is open.
pub(super) type CardChoices = HashMap<String, bool>;

struct Card<'a> {
    workspace: &'a ClientShellWorkspace,
    indented: bool,
    open: bool,
    /// The most urgent state in it, including worktrees folded into it.
    status: AgentStatus,
    /// The key of its group and how many worktrees are hidden, when it is the
    /// repository of some.
    group: Option<(String, usize)>,
    /// `[ui.sidebar.spaces] rows`, when they were changed in the config.
    rows: Vec<Vec<crate::ui::ResolvedToken>>,
    items: Vec<Item>,
}

/// An entry in a card, one or more lines high.
struct Item {
    target: Option<CardTarget>,
    /// The tree before its first line and before those that follow.
    branch: [&'static str; 2],
    /// Where the focus is, or the tab it is in.
    current: bool,
    kind: ItemKind,
}

enum ItemKind {
    Tab(String),
    Pane {
        name: String,
        /// Its folder, when that tells it from others of its name.
        folder: Option<String>,
        agent: Option<AgentRow>,
        /// What runs in it, for its icon (preview).
        kind: Option<String>,
        waiting: bool,
    },
    Note(String),
}

impl Item {
    fn agent(&self) -> Option<&AgentRow> {
        match &self.kind {
            ItemKind::Pane { agent, .. } => agent.as_ref(),
            _ => None,
        }
    }

    /// The columns left for a name in a card this wide inside.
    fn room(&self, width: u16) -> u16 {
        // A space before and after, the tree, and the mark of an agent.
        let mark = u16::from(self.agent().is_some()) * 2;
        width.saturating_sub(2 + display_width(self.branch[0]) + mark)
    }

    /// Whether the words a program has for its agent's state, if any, fit
    /// beside the name. The usual states are a circle and no words.
    fn words_beside(&self, width: u16) -> bool {
        let ItemKind::Pane {
            name,
            agent: Some(agent),
            ..
        } = &self.kind
        else {
            return true;
        };
        agent
            .own_words
            .as_deref()
            .is_none_or(|words| display_width(name) + 1 + display_width(words) <= self.room(width))
    }

    /// What an agent that waits for the user is about.
    fn question(&self) -> Option<&str> {
        self.agent()
            .filter(|agent| agent.status == AgentStatus::Blocked)
            .and_then(|agent| agent.title.as_deref())
    }

    fn height(&self, width: u16) -> u16 {
        match self.agent() {
            Some(agent) if agent.custom => (agent.rows.len() as u16).max(1),
            Some(_) => 1 + u16::from(self.question().is_some() || !self.words_beside(width)),
            None => 1,
        }
    }
}

impl Card<'_> {
    fn indent(&self) -> u16 {
        u16::from(self.indented) * CHILD_INDENT
    }

    /// The first line and the height of each item, from the top of the card,
    /// in a card this wide.
    fn spans(&self, width: u16, gap: u16) -> Vec<(u16, u16)> {
        let mut top = 1 + self.rows.len() as u16;
        self.items
            .iter()
            .map(|item| {
                let height = item.height(width.saturating_sub(2));
                let span = (top, height);
                let gap = gap * u16::from(item.agent().is_some());
                top = top.saturating_add(height).saturating_add(gap);
                span
            })
            .collect()
    }

    fn height(&self, width: u16, gap: u16) -> u16 {
        self.spans(width, gap)
            .last()
            .map_or(1 + self.rows.len() as u16, |(top, height)| top + height)
            + 1
    }
}

/// Whether a workspace's card shows its whole tree.
pub(super) fn card_is_open(
    choices: &CardChoices,
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
) -> bool {
    choices
        .get(&workspace.workspace_id)
        .copied()
        .unwrap_or_else(|| card_opens_itself(snapshot, workspace))
}

/// The active one does; not while a program filters the agents that are shown.
pub(super) fn card_opens_itself(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
) -> bool {
    workspace.focused && snapshot.agent_view_label.is_none()
}

fn workspace_cards<'a>(
    snapshot: &'a ClientShellSnapshot,
    config: &ClientShellConfig,
    collapsed_groups: &HashSet<String>,
    choices: &CardChoices,
) -> Vec<Card<'a>> {
    let order = ordered_agent_pane_ids(snapshot, config.agent_panel_sort);
    let custom_rows = config.spaces.rows != SpacesSidebarConfig::default().rows;
    sidebar::workspace_entries(snapshot, collapsed_groups)
        .into_iter()
        .filter_map(|entry| {
            let workspace = snapshot.workspaces.get(entry.index)?;
            let status = sidebar::displayed_workspace_status(snapshot, workspace, collapsed_groups);
            let open = card_is_open(choices, snapshot, workspace);
            Some(Card {
                workspace,
                indented: entry.indented,
                open,
                status,
                group: sidebar::parent_group_key(snapshot, entry.index).map(|key| {
                    let hidden = if collapsed_groups.contains(&key) {
                        hidden_worktrees(snapshot, &key)
                    } else {
                        0
                    };
                    (key, hidden)
                }),
                rows: if custom_rows {
                    sidebar::workspace_rows(workspace, status, entry.indented, &config.spaces)
                } else {
                    Vec::new()
                },
                items: if open {
                    tree(snapshot, workspace, config)
                } else {
                    agents_only(snapshot, workspace, config, &order)
                },
            })
        })
        .collect()
}

/// The worktrees folded into their repository; the active one stays in view.
fn hidden_worktrees(snapshot: &ClientShellSnapshot, key: &str) -> usize {
    snapshot
        .workspaces
        .iter()
        .filter(|workspace| !workspace.focused)
        .filter_map(|workspace| workspace.worktree.as_ref())
        .filter(|worktree| worktree.key == key && worktree.is_linked_worktree)
        .count()
}

fn pane_item(
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    pane: &ClientShellPane,
    folder: Option<String>,
    branch: [&'static str; 2],
) -> Item {
    let agent = agent_row(snapshot, &pane.pane_id, config, None);
    // A pane on a server that waits for enter says so where a folder goes.
    let folder = if pane.ssh_waiting {
        Some("not connected".to_owned())
    } else {
        folder
    };
    let name = match &agent {
        // The name given by hand, as in its frame, else the agent's.
        Some(agent) => pane.label.clone().unwrap_or_else(|| agent.name.clone()),
        None if pane.name.is_empty() => "window".to_owned(),
        None => pane.name.clone(),
    };
    Item {
        target: Some(CardTarget::Pane(pane.pane_id.clone())),
        branch,
        current: pane.focused,
        kind: ItemKind::Pane {
            kind: pane.kind.clone(),
            waiting: pane.ssh_waiting,
            name,
            folder,
            agent,
        },
    }
}

/// A folded card: its agents, and how many panes there are besides.
fn agents_only(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
    config: &ClientShellConfig,
    order: &[String],
) -> Vec<Item> {
    let panes = || {
        snapshot
            .panes
            .iter()
            .filter(|pane| pane.workspace_id == workspace.workspace_id)
    };
    let mut items = order
        .iter()
        .filter_map(|id| panes().find(|pane| &pane.pane_id == id))
        .map(|pane| pane_item(snapshot, config, pane, None, [""; 2]))
        .collect::<Vec<_>>();
    let count = panes().count();
    if count > items.len() && snapshot.agent_view_label.is_none() {
        items.push(Item {
            target: None,
            branch: [""; 2],
            current: false,
            kind: ItemKind::Note(match count {
                1 => "1 window".to_owned(),
                count => format!("{count} windows"),
            }),
        });
    }
    items
}

/// An open card: its panes, under the name of their tab if somebody has given
/// it one. Those that share a tab without a name are held together by a line.
fn tree(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
    config: &ClientShellConfig,
) -> Vec<Item> {
    let tabs = snapshot
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id == workspace.workspace_id)
        .collect::<Vec<_>>();
    let panes_of = |tab: &ClientShellTab| {
        let id = tab.tab_id.clone();
        let panes = snapshot.panes.iter();
        panes.filter(move |pane| pane.tab_id == id)
    };
    let mut items = Vec::new();
    let several = tabs.len() > 1;
    for tab in tabs {
        let named = super::render::tab_is_named(snapshot, tab);
        if named {
            items.push(Item {
                target: Some(CardTarget::Tab(tab.tab_id.clone())),
                branch: [""; 2],
                current: tab.focused,
                kind: ItemKind::Tab(tab.label.clone()),
            });
        }
        let count = panes_of(tab).count();
        for (index, pane) in panes_of(tab).enumerate() {
            let branch = match (index, index + 1 == count) {
                // One tab is the whole card, and one pane the whole tab.
                _ if !named && (!several || count == 1) => [""; 2],
                (_, true) => ["└ ", "  "],
                (0, false) if !named => ["┌ ", "│ "],
                (_, false) => ["├ ", "│ "],
            };
            let folder = telling_folder(snapshot, pane);
            items.push(pane_item(snapshot, config, pane, folder, branch));
        }
    }
    items
}

/// The folder of a pane when another one of the same name in its workspace is
/// somewhere else.
fn telling_folder(snapshot: &ClientShellSnapshot, pane: &ClientShellPane) -> Option<String> {
    let folder = |pane: &ClientShellPane| pane.foreground_cwd.clone().or_else(|| pane.cwd.clone());
    let here = folder(pane)?;
    snapshot
        .panes
        .iter()
        .filter(|other| other.workspace_id == pane.workspace_id && other.name == pane.name)
        .any(|other| folder(other).is_some_and(|there| there != here))
        .then(|| {
            let path = here.trim_end_matches(['/', '\\']);
            let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
            // A drive or the root is its own name.
            if last.is_empty() || last.ends_with(':') {
                here.clone()
            } else {
                last.to_owned()
            }
        })
}

/// Every line of the sidebar that leads somewhere, with its workspace, from
/// top to bottom.
pub(super) fn sidebar_targets(
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    collapsed_groups: &HashSet<String>,
    choices: &CardChoices,
) -> Vec<(String, CardTarget)> {
    workspace_cards(snapshot, config, collapsed_groups, choices)
        .into_iter()
        .flat_map(|card| {
            let id = card.workspace.workspace_id.clone();
            std::iter::once(CardTarget::Workspace(id.clone()))
                .chain(card.items.into_iter().filter_map(|item| item.target))
                .map(move |target| (id.clone(), target))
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
    buffer.set_style(area, Style::default().bg(palette.sidebar_background()));
    if area.is_empty() {
        return;
    }
    hits.sidebar_divider = Rect::new(area.right() - 1, area.y, 1, area.height);
    // The frame of a pane: orange while the keys go to what is in it.
    let line = if state.selected_workspace_id.is_some() {
        palette.accent
    } else {
        palette.border
    };
    draw_frame(buffer, area, Style::default().fg(line));
    render_top_line(buffer, area, snapshot, config, hits);
    render_bottom_line(buffer, area, snapshot, config, hits);

    let body = Rect::new(
        area.x + 1,
        area.y + 1,
        area.width.saturating_sub(2),
        area.height.saturating_sub(2),
    );
    hits.workspace_body = body;
    let cards = workspace_cards(snapshot, config, state.collapsed_groups, state.card_choices);
    let mut width = body.width;
    let (mut tops, mut total) = card_tops(&cards, width, config);
    let show_scrollbar = total > body.height && body.width > 8;
    if show_scrollbar {
        width = body.width - 1;
        (tops, total) = card_tops(&cards, width, config);
    }
    if body.is_empty() || cards.is_empty() {
        return;
    }

    let max_scroll = total.saturating_sub(body.height);
    let mut scroll = u16::try_from(*state.workspace_scroll)
        .unwrap_or(u16::MAX)
        .min(max_scroll);
    if let Some((top, bottom)) =
        rows_to_reveal(&cards, &tops, width, body.height, snapshot, config, state)
    {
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
    canvas.set_style(
        canvas.area,
        Style::default().bg(palette.sidebar_background()),
    );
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
        let id = &card.workspace.workspace_id;
        let card_width = width.saturating_sub(card.indent());
        let rect = Rect::new(
            card.indent(),
            *top,
            card_width,
            card.height(card_width, config.agents.row_gap),
        );
        let selected = state
            .selected_workspace_id
            .is_some_and(|target| target.matches(state.active_endpoint_id, id));
        let dragged = state.dragged_workspace_id == Some(id.as_str());
        let chosen = selected.then_some(state.selected_line).flatten();
        let drawn = render_card(&mut canvas, rect, card, config, selected, chosen, dragged);
        let Some(rect) = on_screen(rect) else {
            continue;
        };
        hits.workspaces.push(WorkspaceHit {
            rect,
            endpoint_id: ClientEndpointId::Local,
            workspace_id: id.clone(),
            indented: card.indented,
            // Also without a place to click: it says which card is the
            // repository of the worktrees below it.
            group_toggle: card.group.as_ref().map(|(key, _)| {
                (
                    drawn.group.and_then(on_screen).unwrap_or_default(),
                    key.clone(),
                )
            }),
        });
        hits.card_marks.extend(
            drawn
                .mark
                .and_then(on_screen)
                .map(|rect| (rect, id.clone())),
        );
        for (item, rect) in card.items.iter().zip(drawn.items) {
            let (Some(target), Some(rect)) = (&item.target, on_screen(rect)) else {
                continue;
            };
            if let (CardTarget::Pane(pane_id), Some(_)) = (target, item.agent()) {
                hits.agents.push((rect, pane_id.clone()));
            }
            hits.card_lines.push((rect, target.clone()));
        }
    }
    for y in 0..body.height.min(total - scroll) {
        for x in 0..width {
            buffer[(body.x + x, body.y + y)] = canvas[(x, scroll + y)].clone();
        }
    }

    if show_scrollbar {
        let track = Rect::new(body.right() - 1, body.y, 1, body.height);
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

/// The rows something asked to see: what was asked for by name, the line
/// chosen in navigate mode, or the pane that has just got the focus.
fn rows_to_reveal(
    cards: &[Card<'_>],
    tops: &[u16],
    width: u16,
    view: u16,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    state: &mut ShellRenderState<'_>,
) -> Option<(u16, u16)> {
    let asked = state.reveal_card.take();
    let focused = std::mem::take(state.reveal_focused_workspace);
    let navigation = std::mem::take(state.reveal_navigation_workspace);
    let gap = config.agents.row_gap;
    let rows_of = |target: &CardTarget| {
        cards.iter().zip(tops).find_map(|(card, top)| {
            let width = width.saturating_sub(card.indent());
            let whole = (*top, top.saturating_add(card.height(width, gap)));
            if matches!(target, CardTarget::Workspace(id) if *id == card.workspace.workspace_id) {
                return Some(whole);
            }
            let index = card
                .items
                .iter()
                .position(|item| item.target.as_ref() == Some(target))?;
            if whole.1 - whole.0 <= view {
                return Some(whole);
            }
            let (line, height) = card.spans(width, gap)[index];
            Some((top + line, top + line + height))
        })
    };
    let chosen = state
        .selected_workspace_id
        .filter(|_| navigation)
        .map(|target| {
            state
                .selected_line
                .cloned()
                .unwrap_or_else(|| CardTarget::Workspace(target.workspace_id.clone()))
        });
    let active = focused
        .then(|| {
            [
                snapshot.focused_pane_id.clone().map(CardTarget::Pane),
                snapshot
                    .focused_workspace_id
                    .clone()
                    .map(CardTarget::Workspace),
            ]
        })
        .into_iter()
        .flatten()
        .flatten();
    asked
        .into_iter()
        .chain(chosen)
        .chain(active)
        .find_map(|target| rows_of(&target))
}

struct DrawnCard {
    items: Vec<Rect>,
    mark: Option<Rect>,
    /// The words that tell of folded worktrees; a click unfolds them.
    group: Option<Rect>,
}

/// `selected` marks the card navigate mode is in, `chosen` the line in it;
/// without one it is the card itself.
#[allow(clippy::too_many_arguments)]
fn render_card(
    buffer: &mut Buffer,
    area: Rect,
    card: &Card<'_>,
    config: &ClientShellConfig,
    selected: bool,
    chosen: Option<&CardTarget>,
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

    // The name, after the mark that folds the card.
    let mark = if card.open { "▾ " } else { "▸ " };
    let label = sidebar::workspace_label(workspace, card.indented);
    let room = area.width.saturating_sub(6 + display_width(mark));
    let name = format!("{mark}{}", truncate_end(label, room.into()));
    let drawn_name = frame_text(buffer, area, area.y, &name, false, name_style);
    let mark = (!drawn_name.is_empty()).then(|| {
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

    // What the lines above do not say: a state none of them explains, and
    // worktrees that are folded away.
    let urgent = !matches!(card.status, AgentStatus::Idle | AgentStatus::Unknown);
    let explained = card
        .items
        .iter()
        .filter_map(Item::agent)
        .any(|agent| agent.status == card.status);
    let state = if urgent && !explained {
        status_icon(card.status)
    } else {
        ""
    };
    let hidden = match card.group.as_ref().map_or(0, |(_, hidden)| *hidden) {
        0 => String::new(),
        1 => "+1 worktree".to_owned(),
        hidden => format!("+{hidden} worktrees"),
    };
    let words = format!("{state} {hidden}");
    let muted = Style::default().fg(palette.overlay0);
    let words = frame_text(buffer, area, bottom, words.trim(), false, muted);
    if !words.is_empty() {
        let state = Rect {
            width: display_width(state).min(words.width),
            ..words
        };
        buffer.set_style(
            state,
            Style::default().fg(status_color(card.status, palette)),
        );
    }
    if !beside {
        let left = words.width + u16::from(words.width > 0) * 3;
        let room = area.width.saturating_sub(6 + left);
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
                status_icon(card.status),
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
    let items = card
        .spans(area.width, config.agents.row_gap)
        .into_iter()
        .zip(&card.items)
        .map(|((top, height), item)| {
            let rect = Rect::new(inner.x, area.y + top, inner.width, height);
            render_item(buffer, rect, item, config);
            rect
        })
        .collect::<Vec<_>>();

    if selected {
        let chosen = chosen
            .and_then(|line| {
                let mut lines = card.items.iter();
                lines.position(|item| item.target.as_ref() == Some(line))
            })
            .map_or(area, |index| items[index]);
        let background = sidebar::workspace_selection_background(palette);
        buffer.set_style(chosen, Style::default().bg(background));
    } else if dragged {
        buffer.set_style(area, Style::default().bg(palette.surface1));
    }
    DrawnCard {
        items,
        mark,
        group: (!hidden.is_empty() && !words.is_empty()).then_some(words),
    }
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

/// The icon of what runs in a pane, in the style of `[ui] icons`, and its
/// colour. A server that is not connected has its icon in grey.
fn kind_icon(
    kind: &str,
    icons: IconsConfig,
    palette: &Palette,
) -> Option<(&'static str, ratatui::style::Color)> {
    let (symbol, nerd, color) = match kind {
        // A shell has its prompt's last character: `$` for bash and its
        // kind, `>` for PowerShell and cmd.
        "shell" => ("$", "\u{f120}", palette.overlay1),
        "shell-angle" => (">", "\u{f120}", palette.overlay1),
        "ssh" => ("↔", "\u{f048d}", palette.blue),
        "git" => ("±", "\u{e725}", palette.peach),
        "files" => ("≡", "\u{f07b}", palette.yellow),
        "edit" | "editor" => ("¶", "\u{f044}", palette.mauve),
        "view" => ("¶", "\u{f06e}", palette.mauve),
        "diff" => ("≠", "\u{f4d2}", palette.peach),
        _ => return None,
    };
    match icons {
        IconsConfig::Symbols => Some((symbol, color)),
        IconsConfig::Nerd => Some((nerd, color)),
        IconsConfig::Off => None,
    }
}

/// A tab, a pane with or without an agent, or a note, after the tree's lines.
fn render_item(buffer: &mut Buffer, area: Rect, item: &Item, config: &ClientShellConfig) {
    let palette = &config.palette;
    let muted = Style::default().fg(palette.overlay0);
    for y in area.y..area.bottom() {
        let branch = item.branch[usize::from(y > area.y)];
        let line = Style::default().fg(palette.border);
        put_text(buffer, area.x + 1, y, area.width - 1, branch, line);
    }
    let x = area.x + 1 + display_width(item.branch[0]);
    let room = item.room(area.width);
    let (name, folder, agent, kind, waiting) = match &item.kind {
        ItemKind::Tab(label) => {
            let style = if item.current {
                Style::default()
                    .fg(palette.accent)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(palette.overlay1)
            };
            let label = truncate_end(label, room.into());
            put_text(buffer, x, area.y, room, &label, style);
            return;
        }
        ItemKind::Note(text) => {
            put_text(buffer, x, area.y, room, text, muted);
            return;
        }
        ItemKind::Pane {
            name,
            folder,
            agent,
            kind,
            waiting,
        } => (name, folder, agent, kind, *waiting),
    };
    if let Some(agent) = agent.as_ref().filter(|agent| agent.custom) {
        let area = Rect::new(x - 1, area.y, area.right() - x + 1, area.height);
        render_agent_row(buffer, area, agent, config);
        return;
    }
    if item.current {
        let background = Style::default().bg(palette.active_row_bg);
        buffer.set_style(area, background);
    }
    let name_style = if item.current {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(palette.subtext0)
    };
    let right = |buffer: &mut Buffer, text: &str, style| {
        let width = display_width(text);
        put_text(buffer, area.right() - 1 - width, area.y, width, text, style);
    };
    let Some(agent) = agent else {
        // An icon for what runs in it, when there is room for the name too.
        let (x, room, with_icon) = match kind
            .as_deref()
            .and_then(|kind| kind_icon(kind, config.icons, palette))
        {
            Some((icon, color)) if room > 4 => {
                let color = if waiting { palette.overlay0 } else { color };
                put_text(buffer, x, area.y, 1, icon, Style::default().fg(color));
                (x + 2, room - 2, true)
            }
            _ => (x, room, false),
        };
        let shown = truncate_end(name, room.into());
        put_text(buffer, x, area.y, room, &shown, name_style);
        // Its folder, as far as there is room for it. A grey icon already says
        // that a server is not connected: the words then only when they fit.
        let room = room.saturating_sub(display_width(&shown) + 2);
        let words_fit = |words: &str| !(waiting && with_icon) || display_width(words) <= room;
        if let Some(folder) = folder
            .as_deref()
            .filter(|words| room >= 4 && words_fit(words))
        {
            right(buffer, &truncate_end(folder, room.into()), muted);
        }
        return;
    };
    let state_style = Style::default().fg(status_color(agent.status, palette));
    let icon = status_icon(agent.status);
    put_text(buffer, x, area.y, 1, icon, state_style);
    let x = x + 2;
    let shown = truncate_end(name, room.into());
    put_text(buffer, x, area.y, room, &shown, name_style);
    let question = item.question().unwrap_or_default();
    let own_words = agent.own_words.as_deref().unwrap_or_default();
    if item.words_beside(area.width) {
        right(buffer, own_words, state_style);
        if !question.is_empty() {
            let question = truncate_end(question, room.into());
            put_text(buffer, x, area.y + 1, room, &question, muted);
        }
        return;
    }
    let state = truncate_end(own_words, room.into());
    put_text(buffer, x, area.y + 1, room, &state, state_style);
    let used = display_width(&state);
    if !question.is_empty() && used + 6 < room {
        let question = truncate_end(&format!(" · {question}"), (room - used).into());
        put_text(buffer, x + used, area.y + 1, room - used, &question, muted);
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

/// Write `text` with a space around it into a line of the sidebar's frame,
/// `inset` cells from its side. Returns the cells of the text itself.
fn put_in_line(
    buffer: &mut Buffer,
    area: Rect,
    (y, inset, right): (u16, u16, bool),
    text: &str,
    style: Style,
) -> Rect {
    let width = display_width(text);
    if width == 0 {
        return Rect::default();
    }
    let x = if right {
        area.right().saturating_sub(inset + width)
    } else {
        area.x + inset
    };
    let spaced = format!(" {text} ");
    put_text(buffer, x - 1, y, width + 2, &spaced, style);
    Rect::new(x, y, width, 1)
}

/// The name of the frame, and how many agents wait for the user in all of the
/// list, scrolled into view or not. The name gives way to them.
fn render_top_line(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    let waiting = waiting_agents(snapshot);
    let count = match waiting.len() {
        0 => String::new(),
        1 => format!("{} 1 needs you", status_icon(AgentStatus::Blocked)),
        more => format!("{} {more} need you", status_icon(AgentStatus::Blocked)),
    };
    let taken = display_width(&count);
    // Corners, and a space around each text; beside each other they share one.
    let room = area.width.saturating_sub(taken + 4 + u16::from(taken > 0));
    let (title, color) = match snapshot.agent_view_label.as_deref() {
        Some(label) => (truncate_end(label, room.into()), palette.accent),
        None if display_width("workspaces") <= room => ("workspaces".into(), palette.overlay1),
        None => (String::new(), palette.overlay1),
    };
    let both = !title.is_empty() && taken > 0;
    let used = display_width(&title) + taken + u16::from(both) * 3;
    let inset = if used + 6 <= area.width { 3 } else { 2 };
    let style = Style::default().fg(color).add_modifier(Modifier::BOLD);
    put_in_line(buffer, area, (area.y, inset, false), &title, style);
    let style = style.fg(palette.red);
    let place = put_in_line(buffer, area, (area.y, inset, true), &count, style);
    if let Some(first) = waiting.first().filter(|_| config.mouse_capture) {
        hits.waiting_agent = Some((place, first.pane_id.clone()));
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
    let news = super::global_menu::global_menu_attention(snapshot);
    let label = if news { "● menu" } else { "menu" };
    let width = display_width(label);
    // Stretches of line between them only where there is room.
    let (inset, gap) = if area.width >= width + 18 {
        (3, 3)
    } else {
        (2, 1)
    };
    let toggle = put_in_line(buffer, area, (y, inset, true), "«", muted).x;
    hits.sidebar_toggle = Rect::new(toggle - 1, y, 3, 1);
    if !config.mouse_capture {
        return;
    }
    let new = put_in_line(buffer, area, (y, inset, false), "+ new", muted);
    hits.new_workspace = Rect::new(area.x, y, new.right() - area.x, 1);
    let place = (y, area.right() - toggle + gap, true);
    if area.right() - place.1 < new.right() + 1 + width {
        return;
    }
    let menu = put_in_line(buffer, area, place, label, muted);
    if news {
        let style = Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD);
        put_text(buffer, menu.x, y, 1, "●", style);
    }
    hits.global_launcher = Rect::new(menu.x - 1, y, width + 1, 1);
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
                status_icon(agent.agent_status),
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
