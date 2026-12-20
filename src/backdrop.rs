//! What is behind everything that has no background of its own.
//!
//! Normally that is the terminal's own background, and nothing is painted. A
//! light theme in a dark terminal would leave the sidebar, the frames and the
//! shells dark, with dark text on them; so a light theme paints its background
//! itself, and so does a dark one in a terminal known to be light.
//!
//! Programs in the panes wrote their colours for the terminal's background.
//! On the painted one, those that could not be read are made darker, or
//! lighter on a dark one, until they can (see [`Backdrop::readable`]).

use std::collections::HashMap;

use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::app::state::Palette;
use crate::protocol::{color_to_u32, CellData, FrameData};
use crate::terminal_theme::{HostAppearance, RgbColor, TerminalTheme};

/// The contrast text needs to be read without effort (WCAG AA).
const READABLE: f64 = 4.5;

/// The colour a cell has that names none: the terminal's.
const RESET: u32 = 0;

/// The 16 basic colours of a terminal that does not say what they are: on
/// Windows those its consoles start with.
#[cfg(windows)]
const BASIC: [u32; 16] = [
    0x0c0c0c, 0xc50f1f, 0x13a10e, 0xc19c00, 0x0037da, 0x881798, 0x3a96dd, 0xcccccc, //
    0x767676, 0xe74856, 0x16c60c, 0xf9f1a5, 0x3b78ff, 0xb4009e, 0x61d6d6, 0xf2f2f2,
];
#[cfg(not(windows))]
const BASIC: [u32; 16] = [
    0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, //
    0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Backdrop {
    background: RgbColor,
    text: RgbColor,
    host: TerminalTheme,
}

fn rgb(color: Color) -> Option<RgbColor> {
    match color {
        Color::Rgb(r, g, b) => Some(RgbColor { r, g, b }),
        _ => None,
    }
}

fn from_packed(color: u32) -> RgbColor {
    RgbColor {
        r: (color >> 16) as u8,
        g: (color >> 8) as u8,
        b: color as u8,
    }
}

fn packed(color: RgbColor) -> u32 {
    color_to_u32(Color::Rgb(color.r, color.g, color.b))
}

/// `color` moved towards black (or white) by `share`.
fn moved(color: RgbColor, to_black: bool, share: f64) -> RgbColor {
    let end = if to_black { 0.0 } else { 255.0 };
    let channel = |value: u8| {
        let value = f64::from(value);
        (value + (end - value) * share).round() as u8
    };
    RgbColor {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
    }
}

impl Backdrop {
    /// `None` when the terminal's own background is the right one: for a dark
    /// theme in a terminal that is dark or says nothing, and for a theme that
    /// leaves its background to the terminal (`panel_bg = "reset"`).
    pub(crate) fn new(palette: &Palette, host: &TerminalTheme) -> Option<Self> {
        let background = rgb(palette.panel_bg)?;
        let text = rgb(palette.text)?;
        let light = |color: RgbColor| color.inferred_appearance() == HostAppearance::Light;
        (light(background) || host.background.is_some_and(light)).then_some(Self {
            background,
            text,
            host: *host,
        })
    }

    /// The colours a program in a pane is told when it asks for the terminal's.
    pub(crate) fn terminal_theme(&self) -> TerminalTheme {
        TerminalTheme {
            foreground: Some(self.text),
            background: Some(self.background),
            palette: self.host.palette,
        }
    }

    pub(crate) fn appearance(&self) -> HostAppearance {
        self.background.inferred_appearance()
    }

    fn is_light(&self) -> bool {
        self.appearance() == HostAppearance::Light
    }

    /// The number a packed cell colour has among the terminal's 256.
    fn index(color: u32) -> Option<usize> {
        match color >> 24 {
            0 => usize::try_from(color & 0xff).ok()?.checked_sub(1),
            1 => usize::try_from(color & 0xff).ok(),
            _ => None,
        }
    }

    /// A packed cell colour as the terminal shows it, or as good as known.
    fn shown(&self, color: u32) -> Option<RgbColor> {
        if color >> 24 > 1 {
            return Some(from_packed(color));
        }
        let index = Self::index(color)?;
        self.host.palette[index].or_else(|| {
            if let Some(basic) = BASIC.get(index) {
                return Some(from_packed(*basic));
            }
            let color = crate::ghostty::default_palette()[index];
            Some(RgbColor {
                r: color.r,
                g: color.g,
                b: color.b,
            })
        })
    }

    /// `color` as it goes to the terminal: what was reckoned with, where the
    /// terminal could show something else.
    fn certain(&self, color: u32) -> u32 {
        match Self::index(color) {
            Some(index) if index < BASIC.len() && self.host.palette[index].is_none() => {
                self.shown(color).map_or(color, packed)
            }
            _ => color,
        }
    }

    /// `color` as text on the background: itself where it can be read, else
    /// the same hue darker, or lighter on a dark background. Grey and white
    /// stand for plain text, so the stronger one is, the closer it comes to the
    /// theme's text.
    fn readable(&self, color: RgbColor) -> RgbColor {
        if color.contrast_ratio(self.background) >= READABLE {
            return color;
        }
        let channels = [color.r, color.g, color.b];
        let (least, most) = (
            channels.into_iter().min().unwrap_or_default(),
            channels.into_iter().max().unwrap_or_default(),
        );
        let mut wanted = READABLE;
        if most - least <= 24 {
            let text = self.text.contrast_ratio(self.background);
            let strength = f64::from(most) / 255.0;
            let strength = if self.is_light() {
                strength
            } else {
                1.0 - strength
            };
            wanted += (text - READABLE) * strength;
            if strength > 0.95 || wanted <= READABLE {
                return self.text;
            }
        }
        // The least change that reaches the contrast.
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..12 {
            let middle = (low + high) / 2.0;
            let candidate = moved(color, self.is_light(), middle);
            if candidate.contrast_ratio(self.background) < wanted {
                low = middle;
            } else {
                high = middle;
            }
        }
        moved(color, self.is_light(), high)
    }

    /// Text without a colour of its own on a background a program chose.
    fn text_on(&self, background: RgbColor) -> RgbColor {
        let black = RgbColor { r: 0, g: 0, b: 0 };
        let white = moved(black, false, 1.0);
        let on_it = |color: &RgbColor| color.contrast_ratio(background);
        [self.text, self.background]
            .into_iter()
            .find(|color| on_it(color) >= READABLE)
            .unwrap_or(if on_it(&black) > on_it(&white) {
                black
            } else {
                white
            })
    }

    /// Paint a whole frame; `panes` are the places programs draw in.
    pub(crate) fn paint_frame(&self, frame: &mut FrameData, panes: &[Rect]) {
        let width = usize::from(frame.width);
        let mut painter = Painter::new(self);
        for pane in panes {
            let columns = usize::from(pane.x)..usize::from(pane.right().min(frame.width));
            for y in pane.y..pane.bottom().min(frame.height) {
                let row = usize::from(y) * width;
                if let Some(cells) = frame
                    .cells
                    .get_mut(row + columns.start..row + columns.end.max(columns.start))
                {
                    painter.program(cells);
                }
            }
        }
        painter.own(&mut frame.cells);
    }
}

/// Paints cells of one frame, or of a change to it.
pub(crate) struct Painter<'a> {
    backdrop: &'a Backdrop,
    background: u32,
    text: u32,
    known: HashMap<u32, u32>,
}

impl<'a> Painter<'a> {
    pub(crate) fn new(backdrop: &'a Backdrop) -> Self {
        Self {
            backdrop,
            background: packed(backdrop.background),
            text: packed(backdrop.text),
            known: HashMap::new(),
        }
    }

    /// Cells Liska drew, whose colours are the theme's already.
    pub(crate) fn own(&self, cells: &mut [CellData]) {
        for cell in cells {
            if cell.bg == RESET {
                cell.bg = self.background;
            }
            if cell.fg == RESET {
                cell.fg = self.text;
            }
        }
    }

    /// Cells a program drew, with the colours of a terminal in mind.
    pub(crate) fn program(&mut self, cells: &mut [CellData]) {
        for cell in cells {
            if cell.bg != RESET {
                // Both colours chosen: they belong together.
                if cell.fg == RESET {
                    let on = self.backdrop.shown(cell.bg);
                    cell.fg = on.map_or(self.text, |on| packed(self.backdrop.text_on(on)));
                    cell.bg = self.backdrop.certain(cell.bg);
                }
                continue;
            }
            cell.bg = self.background;
            if cell.fg == RESET {
                cell.fg = self.text;
            } else if !is_picture(&cell.symbol) {
                let backdrop = self.backdrop;
                cell.fg = *self.known.entry(cell.fg).or_insert_with_key(|color| {
                    let Some(shown) = backdrop.shown(*color) else {
                        return *color;
                    };
                    let readable = backdrop.readable(shown);
                    if readable == shown {
                        backdrop.certain(*color)
                    } else {
                        packed(readable)
                    }
                });
            }
        }
    }
}

/// Blocks that make up pictures and bars, and the slanted ends of a prompt's
/// parts, which have to match the background beside them.
fn is_picture(symbol: &str) -> bool {
    symbol.chars().next().is_some_and(|c| {
        matches!(c, '\u{2580}'..='\u{259f}' | '\u{e0b0}'..='\u{e0d7}' | '\u{1fb00}'..='\u{1fbff}')
    })
}

#[cfg(test)]
mod tests;
