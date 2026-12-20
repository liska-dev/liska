use super::*;
use crate::api::schema::AgentStatus;
use crate::ui::truncate_end;

const TAB_SCROLL_BUTTON_WIDTH: u16 = 3;
const MIN_TAB_STRIP_WIDTH: u16 =
    MIN_TAB_WIDTH + NEW_TAB_WIDTH + TAB_SCROLL_BUTTON_WIDTH.saturating_mul(2);

/// The bar's height where every tab has a box of its own, round as the frame of
/// a pane. In a bar of one row thin lines stand between the tabs.
pub(in crate::client::shell) const TAB_BOX_HEIGHT: u16 = 3;

/// A name is shortened to no less than this before the tabs scroll.
const MIN_NAME: u16 = 8;

/// What stands in a tab: its name, and what else there is to say.
struct TabFace<'a> {
    tab: &'a ClientShellTab,
    name: &'a str,
    /// The most urgent state of the agents in it.
    agents: Option<AgentStatus>,
    closes: bool,
}

impl<'a> TabFace<'a> {
    fn new(tab: &'a ClientShellTab, snapshot: &ClientShellSnapshot, mouse: bool) -> Self {
        let agents = snapshot.agents.iter();
        Self {
            name: tab_name(snapshot, tab),
            agents: agents
                .filter(|agent| agent.tab_id == tab.tab_id)
                .map(|agent| agent.agent_status)
                .max_by_key(|status| status_priority(*status)),
            closes: tab.focused && mouse,
            tab,
        }
    }

    /// The parts with their styles, the name cut to `cap` columns. The open tab
    /// is never shortened.
    fn parts(&self, cap: u16, palette: &Palette) -> Vec<(String, Style)> {
        let plain = Style::default().bg(palette.panel_bg);
        let faint = plain.fg(palette.overlay0);
        let open = Style::default()
            .fg(palette.accent_foreground())
            .bg(palette.accent);
        let style = |style| if self.tab.focused { open } else { style };
        let mut parts = vec![if self.tab.focused {
            (self.name.to_owned(), open.add_modifier(Modifier::BOLD))
        } else {
            let name = truncate_end(self.name, cap.into());
            (name, plain.fg(palette.overlay1))
        }];
        if let Some(status) = self.agents {
            // On the accent the shape alone says it.
            let state = plain.fg(status_color(status, palette));
            parts.push((format!(" {}", status_icon(status)), style(state)));
        }
        if self.tab.zoomed {
            parts.push((" Z".to_owned(), style(faint)));
        }
        if self.closes {
            parts.push((" ×".to_owned(), open));
        }
        parts
    }

    /// With `around` it: a space on either side, and its lines.
    fn width(&self, cap: u16, around: u16, palette: &Palette) -> u16 {
        let parts = self.parts(cap, palette);
        parts
            .iter()
            .map(|(text, _)| display_width(text))
            .fold(around, u16::saturating_add)
    }
}

/// The name a tab has been given, or what the server calls it. A tab's place is
/// no name; only a server that does not name its tabs yet leaves nothing else.
pub(in crate::client::shell) fn tab_name<'a>(
    snapshot: &ClientShellSnapshot,
    tab: &'a ClientShellTab,
) -> &'a str {
    if tab.name.is_empty() || tab_is_named(snapshot, tab) {
        &tab.label
    } else {
        &tab.name
    }
}

/// Whether somebody has given the tab a name.
pub(in crate::client::shell) fn tab_is_named(
    snapshot: &ClientShellSnapshot,
    tab: &ClientShellTab,
) -> bool {
    let mut tabs = snapshot
        .tabs
        .iter()
        .filter(|other| other.workspace_id == tab.workspace_id);
    let place = tabs.position(|other| other.tab_id == tab.tab_id);
    tab.custom_label && place.is_none_or(|index| tab.label != (index + 1).to_string())
}

pub(crate) fn render_tab_bar(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    tab_scroll: &mut usize,
    reveal_focused_tab: &mut bool,
    tab_drag_insert_index: Option<usize>,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    buffer.set_style(area, Style::default().bg(palette.panel_bg));
    let tabs = snapshot
        .tabs
        .iter()
        .filter(|tab| Some(tab.workspace_id.as_str()) == snapshot.focused_workspace_id.as_deref())
        .collect::<Vec<_>>();
    // Boxes reach over all rows; what stands in the bar is in the middle one.
    let boxed = area.height >= TAB_BOX_HEIGHT;
    let bar = area;
    let area = Rect::new(area.x, area.y + area.height / 2, area.width, 1);
    let content = tab_bar_content_area(snapshot, area);
    let mouse_chrome = config.mouse_capture;
    let faces = tabs
        .iter()
        .map(|tab| TabFace::new(tab, snapshot, mouse_chrome))
        .collect::<Vec<_>>();
    let widths = |cap: u16| {
        let widths = faces
            .iter()
            .map(|face| face.width(cap, if boxed { 4 } else { 3 }, palette));
        widths.collect::<Vec<_>>()
    };
    let new_tab_width = if mouse_chrome { NEW_TAB_WIDTH } else { 0 };
    // A box has both its lines. Without boxes a tab shares them with the next
    // ones, and only the first one has another before it.
    let first_line = u16::from(!boxed);
    let total = |widths: &[u16]| {
        let tabs = widths.iter().copied();
        let tabs = tabs.fold(first_line, u16::saturating_add);
        tabs.saturating_add(new_tab_width)
    };
    // Where they do not all fit, the long names get shorter first.
    let longest = faces.iter().map(|face| display_width(face.name)).max();
    let cap = (MIN_NAME..=longest.unwrap_or(0).max(MIN_NAME))
        .rev()
        .find(|cap| total(&widths(*cap)) <= content.width)
        .unwrap_or(MIN_NAME);
    let desired_widths = widths(cap);
    let overflow = total(&desired_widths) > content.width
        && (!mouse_chrome || content.width >= MIN_TAB_STRIP_WIDTH);
    let available = if overflow && mouse_chrome {
        content
            .width
            .saturating_sub(NEW_TAB_WIDTH)
            .saturating_sub(TAB_SCROLL_BUTTON_WIDTH.saturating_mul(2))
    } else {
        content.width.saturating_sub(new_tab_width)
    }
    .saturating_sub(first_line);
    let max_scroll = max_tab_scroll(&desired_widths, available);
    if !overflow {
        *tab_scroll = 0;
    } else if *reveal_focused_tab {
        if let Some(focused) = tabs.iter().position(|tab| tab.focused) {
            *tab_scroll = centered_tab_scroll(focused, &desired_widths, available).min(max_scroll);
        }
    } else {
        *tab_scroll = (*tab_scroll).min(max_scroll);
    }
    *reveal_focused_tab = false;

    let mut x = content.x;
    let tab_right = if overflow && mouse_chrome {
        hits.tab_scroll_left = Rect::new(
            content.x,
            bar.y,
            TAB_SCROLL_BUTTON_WIDTH.min(content.width),
            bar.height,
        );
        put_text(
            buffer,
            hits.tab_scroll_left.x,
            content.y,
            hits.tab_scroll_left.width,
            " < ",
            Style::default()
                .fg(if *tab_scroll > 0 {
                    palette.overlay1
                } else {
                    palette.overlay0
                })
                .bg(palette.panel_bg),
        );
        x = hits.tab_scroll_left.right();
        content
            .right()
            .saturating_sub(NEW_TAB_WIDTH + TAB_SCROLL_BUTTON_WIDTH)
    } else {
        content.right().saturating_sub(new_tab_width)
    };

    let border = |open: bool| {
        let line = if open { palette.accent } else { palette.border };
        Style::default().fg(line).bg(palette.panel_bg)
    };
    let mut first_visible = None;
    let mut last_visible = None;
    if !boxed && x < tab_right {
        let open = faces.get(*tab_scroll).is_some_and(|face| face.tab.focused);
        put_text(buffer, x, area.y, 1, "│", border(open));
        x += 1;
    }
    for (index, face) in faces.iter().enumerate().skip(*tab_scroll) {
        let desired = desired_widths[index];
        let width = desired.min(tab_right.saturating_sub(x));
        if width == 0 {
            break;
        }
        let whole = width == desired;
        let tab = face.tab;
        // All of its box, or what is between its lines.
        let rect = match boxed {
            true => Rect::new(x, bar.y, width, TAB_BOX_HEIGHT),
            false => Rect::new(x, area.y, width - u16::from(whole), 1),
        };
        let side = u16::from(boxed);
        let inside = Rect {
            x: rect.x + side,
            y: area.y,
            width: rect.width - (side + u16::from(boxed && whole)).min(rect.width),
            height: 1,
        };
        if boxed {
            draw_box(buffer, rect, whole, border(tab.focused));
        }
        if tab.focused {
            buffer.set_style(inside, Style::default().bg(palette.accent));
        }
        let mut at = inside.x + 1;
        for (text, style) in face.parts(cap, palette) {
            let room = inside.right().saturating_sub(at);
            put_text(buffer, at, area.y, room, &text, style);
            at = at.saturating_add(display_width(&text));
        }
        if whole && !boxed {
            let next = faces.get(index + 1);
            let open = tab.focused || next.is_some_and(|next| next.tab.focused);
            put_text(buffer, rect.right(), rect.y, 1, "│", border(open));
        }
        if face.closes && whole {
            // The mark and a cell on either side, so that it is easy to hit.
            let close = Rect::new(inside.right() - 3, area.y, 3, 1);
            hits.tab_close = Some((close, tab.tab_id.clone()));
        }
        hits.tabs.push((rect, tab.tab_id.clone()));
        first_visible.get_or_insert(index);
        last_visible = Some(index);
        x = x.saturating_add(width);
        if width < desired {
            break;
        }
    }

    if overflow && mouse_chrome {
        hits.tab_scroll_right = Rect::new(tab_right, bar.y, TAB_SCROLL_BUTTON_WIDTH, bar.height);
        let can_scroll_right = *tab_scroll < max_scroll;
        put_text(
            buffer,
            hits.tab_scroll_right.x,
            area.y,
            hits.tab_scroll_right.width,
            " > ",
            Style::default()
                .fg(if can_scroll_right {
                    palette.overlay1
                } else {
                    palette.overlay0
                })
                .bg(palette.panel_bg),
        );
        hits.new_tab = Rect::new(
            hits.tab_scroll_right.right(),
            bar.y,
            content
                .right()
                .saturating_sub(hits.tab_scroll_right.right())
                .min(NEW_TAB_WIDTH),
            bar.height,
        );
    } else if mouse_chrome {
        hits.new_tab = Rect::new(
            x.min(content.right()),
            bar.y,
            content.right().saturating_sub(x).min(NEW_TAB_WIDTH),
            bar.height,
        );
    }
    if mouse_chrome {
        put_text(
            buffer,
            hits.new_tab.x,
            area.y,
            hits.new_tab.width,
            " + ",
            Style::default().fg(palette.overlay1).bg(palette.panel_bg),
        );
    }

    if first_visible.is_some_and(|index| index > 0) {
        let ellipsis_x = if hits.tab_scroll_left.width > 0 {
            hits.tab_scroll_left.right()
        } else {
            content.x
        };
        put_text(
            buffer,
            ellipsis_x,
            area.y,
            u16::from(ellipsis_x < content.right()),
            "…",
            Style::default().fg(palette.overlay0),
        );
    }
    if last_visible.is_some_and(|index| index + 1 < tabs.len()) {
        let ellipsis_x = if hits.tab_scroll_right.width > 0 {
            hits.tab_scroll_right.x.saturating_sub(1)
        } else {
            content.right().saturating_sub(1)
        };
        put_text(
            buffer,
            ellipsis_x,
            area.y,
            u16::from(ellipsis_x >= content.x && ellipsis_x < content.right()),
            "…",
            Style::default().fg(palette.overlay0),
        );
    }

    if let Some(insert_index) = tab_drag_insert_index {
        if let Some(indicator_x) = tab_drop_indicator_x(hits, &tabs, insert_index) {
            let indicator_x = indicator_x.min(content.right().saturating_sub(1));
            for y in bar.top()..bar.bottom() {
                put_text(
                    buffer,
                    indicator_x,
                    y,
                    1,
                    "┃",
                    Style::default().fg(palette.accent),
                );
            }
        }
    }
    render_tab_bar_status(buffer, area, snapshot, palette);
}

pub(crate) fn tab_bar_status_width(snapshot: &ClientShellSnapshot) -> u16 {
    let content = snapshot.tab_bar_right.iter().fold(0u16, |width, segment| {
        width.saturating_add(display_width(&segment.text))
    });
    let separators = snapshot.tab_bar_right.len().saturating_sub(1);
    content.saturating_add(
        display_width(&snapshot.tab_bar_right_separator)
            .saturating_mul(separators.min(u16::MAX as usize) as u16),
    )
}

fn tab_bar_status_area(snapshot: &ClientShellSnapshot, area: Rect) -> Option<Rect> {
    let width = tab_bar_status_width(snapshot);
    if width == 0 {
        return None;
    }
    let reserved = width.saturating_add(1);
    (area.width.saturating_sub(reserved) >= MIN_TAB_STRIP_WIDTH)
        .then(|| Rect::new(area.right().saturating_sub(width), area.y, width, 1))
}

fn tab_bar_content_area(snapshot: &ClientShellSnapshot, area: Rect) -> Rect {
    let reserved = tab_bar_status_area(snapshot, area)
        .map(|status| status.width.saturating_add(1))
        .unwrap_or(0);
    Rect {
        width: area.width.saturating_sub(reserved),
        ..area
    }
}

fn render_tab_bar_status(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    palette: &Palette,
) {
    let Some(status) = tab_bar_status_area(snapshot, area) else {
        return;
    };
    let separator_width = display_width(&snapshot.tab_bar_right_separator);
    let mut x = status.x;
    for (index, segment) in snapshot.tab_bar_right.iter().enumerate() {
        if index > 0 && separator_width > 0 {
            put_text(
                buffer,
                x,
                area.y,
                separator_width,
                &snapshot.tab_bar_right_separator,
                Style::default().fg(palette.overlay0).bg(palette.panel_bg),
            );
            x = x.saturating_add(separator_width);
        }
        let width = display_width(&segment.text);
        let style = if segment.accent {
            Style::default()
                .fg(palette.accent_foreground())
                .bg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.overlay1).bg(palette.panel_bg)
        };
        put_text(buffer, x, area.y, width, &segment.text, style);
        x = x.saturating_add(width);
    }
}

/// The round box of a tab, open on the right where the bar cuts it off.
fn draw_box(buffer: &mut Buffer, rect: Rect, whole: bool, style: Style) {
    let rows = [("╭", "─", "╮"), ("│", " ", "│"), ("╰", "─", "╯")];
    for (y, (left, line, right)) in (rect.top()..rect.bottom()).zip(rows) {
        for x in rect.left()..rect.right() {
            let symbol = match x {
                x if x == rect.left() => left,
                x if whole && x + 1 == rect.right() => right,
                _ => line,
            };
            put_text(buffer, x, y, 1, symbol, style);
        }
    }
}

fn tab_drop_indicator_x(
    hits: &ShellHitMap,
    tabs: &[&ClientShellTab],
    insert_index: usize,
) -> Option<u16> {
    let visible = hits
        .tabs
        .iter()
        .filter_map(|(rect, tab_id)| {
            tabs.iter()
                .position(|tab| tab.tab_id == *tab_id)
                .map(|index| (index, *rect))
        })
        .collect::<Vec<_>>();
    let (first_index, first_rect) = *visible.first()?;
    let (last_index, last_rect) = *visible.last()?;
    // On the line before a tab, which belongs to it only where it has a box.
    let line = u16::from(first_rect.height == 1);
    if insert_index == 0 {
        return Some(if first_index == 0 {
            first_rect.x.saturating_sub(line)
        } else {
            hits.tab_scroll_left.right()
        });
    }
    if let Some((_, rect)) = visible.iter().find(|(index, _)| *index == insert_index) {
        return Some(rect.x.saturating_sub(line));
    }
    if insert_index >= tabs.len() {
        return Some(if last_index + 1 >= tabs.len() {
            last_rect.right()
        } else {
            hits.tab_scroll_right.x.saturating_sub(1)
        });
    }
    None
}

fn centered_tab_scroll(focused: usize, widths: &[u16], available: u16) -> usize {
    let mut best = focused;
    let mut best_distance = u16::MAX;
    for start in 0..=focused {
        let before = widths
            .iter()
            .copied()
            .enumerate()
            .skip(start)
            .take(focused.saturating_sub(start))
            .fold(0u16, |width, (_, tab)| width.saturating_add(tab));
        if before >= available {
            continue;
        }
        let focused_width = widths[focused].min(available.saturating_sub(before));
        let center = before.saturating_mul(2).saturating_add(focused_width);
        let distance = center.abs_diff(available);
        if distance <= best_distance {
            best_distance = distance;
            best = start;
        }
    }
    best
}

fn max_tab_scroll(widths: &[u16], available: u16) -> usize {
    let Some((&last, preceding)) = widths.split_last() else {
        return 0;
    };
    let mut start = preceding.len();
    let mut used = u32::from(last);
    // Keep the longest fully visible suffix, not merely a sliver of the last tab.
    // An oversized last tab must still be reachable at the start of the strip.
    for width in preceding.iter().rev() {
        let required = used + u32::from(*width);
        if required > u32::from(available) {
            break;
        }
        used = required;
        start -= 1;
    }
    start
}

#[cfg(test)]
mod tests {
    use super::max_tab_scroll;

    #[test]
    fn trailing_scroll_limit_accounts_for_full_widths() {
        for (widths, available, expected) in [
            (&[][..], 0, 0),
            (&[8, 13][..], 0, 1),
            (&[8, 13][..], 1, 1),
            (&[8, 13][..], 12, 1),
            (&[8, 13][..], 20, 1),
            (&[8, 13][..], 21, 0),
            (&[8, 13][..], 30, 0),
            (&[8, u16::MAX][..], u16::MAX, 1),
        ] {
            assert_eq!(
                max_tab_scroll(widths, available),
                expected,
                "widths={widths:?}, available={available}"
            );
        }
    }
}
