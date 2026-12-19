//! A progress box for work running in the background, drawn by a tool from
//! `Tool::render_overlay`. It is not a dialog: the tool keeps the keys and
//! decides what cancels.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Widget};
use termide_theme::Theme;

/// What the box shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    /// On the top border ("Copy").
    pub title: String,
    /// What is being worked on (a file name), may be empty.
    pub item: String,
    /// Done so far, 0.0 to 1.0; `None` draws a moving marker.
    pub fraction: Option<f64>,
    /// A line under the bar ("12 / 40 files, 3.1 MB/s").
    pub detail: String,
    /// On the bottom border ("Esc cancel").
    pub hint: String,
    /// Advances the marker of an indeterminate bar.
    pub tick: usize,
}

const WIDTH: u16 = 56;
const HEIGHT: u16 = 6;

/// Draw `progress` centred in `area`.
pub fn render(progress: &Progress, area: Rect, buf: &mut Buffer, theme: &Theme) {
    let width = WIDTH.min(area.width.saturating_sub(2));
    if width < 12 || area.height < HEIGHT {
        return;
    }
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - HEIGHT) / 2,
        width,
        HEIGHT,
    );
    Clear.render(rect, buf);
    let style = Style::default().fg(theme.fg).bg(theme.bg);
    let border = Style::default().fg(theme.accented_fg).bg(theme.bg);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(border)
        .style(style)
        .title(Line::from(Span::styled(
            format!(" {} ", progress.title),
            border.add_modifier(Modifier::BOLD),
        )));
    if !progress.hint.is_empty() {
        block = block.title_bottom(Line::from(Span::styled(
            format!(" {} ", progress.hint),
            Style::default().fg(theme.disabled).bg(theme.bg),
        )));
    }
    let inner = block.inner(rect);
    block.render(rect, buf);

    let room = inner.width as usize;
    buf.set_line(
        inner.x,
        inner.y,
        &Line::styled(clip(&progress.item, room), style),
        inner.width,
    );

    let cells = room.saturating_sub(7);
    let mut bar = String::with_capacity(room * 3);
    let label = match progress.fraction {
        Some(fraction) => {
            let fraction = fraction.clamp(0.0, 1.0);
            let filled = (fraction * cells as f64).round() as usize;
            bar.extend(std::iter::repeat_n('█', filled));
            bar.extend(std::iter::repeat_n('░', cells - filled));
            format!(" {:>3}%", (fraction * 100.0).round() as u32)
        }
        None => {
            let at = if cells == 0 { 0 } else { progress.tick % cells };
            for i in 0..cells {
                bar.push(if i == at { '█' } else { '░' });
            }
            String::new()
        }
    };
    let line = Line::from(vec![
        Span::styled(bar, Style::default().fg(theme.accented_fg).bg(theme.bg)),
        Span::styled(label, style),
    ]);
    buf.set_line(inner.x, inner.y + 1, &line, inner.width);
    buf.set_line(
        inner.x,
        inner.y + 3,
        &Line::styled(
            clip(&progress.detail, room),
            Style::default().fg(theme.disabled).bg(theme.bg),
        ),
        inner.width,
    );
}

/// `text` cut to `width` columns, keeping the end (a path's file name).
fn clip(text: &str, width: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    let total: usize = text.chars().map(|c| c.width().unwrap_or(0)).sum();
    if total <= width {
        return text.to_string();
    }
    let mut keep = Vec::new();
    let mut used = 1;
    for ch in text.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        keep.push(ch);
    }
    std::iter::once('…').chain(keep.into_iter().rev()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(buf: &Buffer, area: Rect) -> String {
        (area.y..area.y + area.height)
            .map(|y| {
                (area.x..area.x + area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn box_shows_title_item_percent_and_hint() {
        let area = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(area);
        let progress = Progress {
            title: "Copy".into(),
            item: "big.bin".into(),
            fraction: Some(0.5),
            detail: "1 / 2 files".into(),
            hint: "Esc cancel".into(),
            tick: 0,
        };
        render(&progress, area, &mut buf, Theme::get_by_name("default"));
        let screen = text(&buf, area);
        assert!(screen.contains(" Copy "), "{screen}");
        assert!(screen.contains("big.bin"));
        assert!(screen.contains(" 50%"));
        assert!(screen.contains("1 / 2 files"));
        assert!(screen.contains("Esc cancel"));
    }

    #[test]
    fn long_items_keep_their_end_and_tiny_areas_draw_nothing() {
        assert_eq!(clip("abcdefgh", 5), "…efgh");
        let area = Rect::new(0, 0, 10, 3);
        let mut buf = Buffer::empty(area);
        render(
            &Progress::default(),
            area,
            &mut buf,
            Theme::get_by_name("default"),
        );
        assert_eq!(text(&buf, area).trim(), "");
    }
}
