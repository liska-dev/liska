//! Liska's frame: thin lines with round corners, and the name of what is
//! inside in the top line. Panes, sidebar cards, dialogs and menus share it.

use ratatui::{buffer::Buffer, layout::Rect, style::Style};

pub(crate) const TOP_LEFT: &str = "╭";
pub(crate) const TOP_RIGHT: &str = "╮";
pub(crate) const BOTTOM_LEFT: &str = "╰";
pub(crate) const BOTTOM_RIGHT: &str = "╯";
const HORIZONTAL: &str = "─";
const VERTICAL: &str = "│";

/// Draw the frame of `area` in `line`. Returns what is inside it, or `None`
/// when there is no room for a frame.
pub(crate) fn draw_frame(buffer: &mut Buffer, area: Rect, line: Style) -> Option<Rect> {
    if area.width < 2 || area.height < 2 {
        return None;
    }
    let (right, bottom) = (area.right() - 1, area.bottom() - 1);
    let mut put = |x, y, symbol: &str| {
        if let Some(cell) = buffer.cell_mut((x, y)) {
            cell.set_symbol(symbol).set_style(line);
        }
    };
    for x in area.x + 1..right {
        put(x, area.y, HORIZONTAL);
        put(x, bottom, HORIZONTAL);
    }
    for y in area.y + 1..bottom {
        put(area.x, y, VERTICAL);
        put(right, y, VERTICAL);
    }
    put(area.x, area.y, TOP_LEFT);
    put(right, area.y, TOP_RIGHT);
    put(area.x, bottom, BOTTOM_LEFT);
    put(right, bottom, BOTTOM_RIGHT);
    Some(Rect::new(
        area.x + 1,
        area.y + 1,
        area.width - 2,
        area.height - 2,
    ))
}

/// Write `text` into the top or bottom line of the frame of `area`, with one
/// space around it: from the left corner, or up to the right one. Returns the
/// cells of the text itself, empty when it does not fit.
pub(crate) fn frame_text(
    buffer: &mut Buffer,
    area: Rect,
    row: u16,
    text: &str,
    right: bool,
    style: Style,
) -> Rect {
    let width = unicode_width::UnicodeWidthStr::width(text) as u16;
    // A corner, a stretch of line and a space on either side.
    if width == 0 || area.width < width.saturating_add(6) {
        return Rect::default();
    }
    let x = if right {
        area.right() - width - 3
    } else {
        area.x + 3
    };
    buffer.set_string(x - 1, row, format!(" {text} "), style);
    Rect::new(x, row, width, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(buffer: &Buffer) -> Vec<String> {
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn frames_have_round_corners_and_carry_text() {
        let area = Rect::new(0, 0, 20, 3);
        let mut buffer = Buffer::empty(area);
        let inner = draw_frame(&mut buffer, area, Style::default());
        assert_eq!(inner, Some(Rect::new(1, 1, 18, 1)));
        let name = frame_text(&mut buffer, area, 0, "name", false, Style::default());
        let note = frame_text(&mut buffer, area, 2, "note", true, Style::default());
        assert_eq!(
            rows(&buffer),
            [
                "╭─ name ───────────╮",
                "│                  │",
                "╰─────────── note ─╯"
            ]
        );
        assert_eq!((name.x, note.x, note.width), (3, 13, 4));
    }

    #[test]
    fn nothing_is_drawn_where_it_does_not_fit() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 2));
        assert_eq!(
            draw_frame(&mut buffer, Rect::new(0, 0, 1, 2), Style::default()),
            None
        );
        let area = Rect::new(0, 0, 8, 2);
        assert!(frame_text(&mut buffer, area, 0, "long", false, Style::default()).is_empty());
    }
}
