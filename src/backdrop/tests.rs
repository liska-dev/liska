use super::*;
use crate::config::THEME_NAMES;

const DARK: RgbColor = RgbColor {
    r: 12,
    g: 12,
    b: 12,
};
const WHITE: RgbColor = RgbColor {
    r: 255,
    g: 255,
    b: 255,
};
const LIGHT_THEMES: [&str; 9] = [
    "liska-light",
    "catppuccin-latte",
    "tokyo-night-day",
    "gruvbox-light",
    "one-light",
    "solarized-light",
    "kanagawa-lotus",
    "rose-pine-dawn",
    "liska-light",
];

fn host(background: Option<RgbColor>) -> TerminalTheme {
    TerminalTheme {
        background,
        ..Default::default()
    }
}

fn backdrop(theme: &str, background: Option<RgbColor>) -> Option<Backdrop> {
    Backdrop::new(&Palette::from_name(theme).unwrap(), &host(background))
}

fn cell(symbol: &str, fg: Color, bg: Color) -> CellData {
    let mut cell = ratatui::buffer::Cell::default();
    cell.set_symbol(symbol).set_fg(fg).set_bg(bg);
    CellData::from_ratatui_cell(&cell)
}

#[test]
fn light_themes_paint_and_dark_ones_only_in_a_light_terminal() {
    for name in THEME_NAMES {
        let light = LIGHT_THEMES.contains(name);
        let own = *name == "terminal";
        for dark in [None, Some(DARK)] {
            assert_eq!(backdrop(name, dark).is_some(), light, "{name} {dark:?}");
        }
        assert_eq!(backdrop(name, Some(WHITE)).is_some(), !own, "{name}");
    }
    // Who wants the terminal's background gets it.
    let mut palette = Palette::from_name("liska-light").unwrap();
    palette.panel_bg = Color::Reset;
    assert_eq!(Backdrop::new(&palette, &host(Some(DARK))), None);
}

#[test]
fn programs_are_told_the_painted_colours() {
    let solarized = backdrop("solarized-light", Some(DARK)).unwrap();
    let told = solarized.terminal_theme();
    let palette = Palette::from_name("solarized-light").unwrap();
    assert_eq!(told.background, rgb(palette.panel_bg));
    assert_eq!(told.foreground, rgb(palette.text));
    assert_eq!(solarized.appearance(), HostAppearance::Light);
    let dark = backdrop("liska", Some(WHITE)).unwrap();
    assert_eq!(dark.appearance(), HostAppearance::Dark);
}

#[test]
fn every_colour_a_program_writes_can_be_read() {
    let mut cases: Vec<(&str, RgbColor)> = LIGHT_THEMES.map(|name| (name, DARK)).to_vec();
    cases.extend([("liska", WHITE), ("solarized", WHITE), ("dracula", WHITE)]);
    for (theme, terminal) in cases {
        let backdrop = backdrop(theme, Some(terminal)).unwrap();
        // The theme's own text sets the limit where it is fainter (Solarized).
        let best = backdrop.text.contrast_ratio(backdrop.background);
        let enough = READABLE.min(best) - 0.05;
        let shades = [0, 60, 118, 170, 204, 242, 255];
        let colours = (0..=255).map(Color::Indexed).chain(
            shades
                .iter()
                .flat_map(|r| shades.iter().map(move |g| (*r, *g)))
                .flat_map(|(r, g)| shades.iter().map(move |b| Color::Rgb(r, g, *b))),
        );
        for colour in colours {
            let mut cells = [cell("x", colour, Color::Reset)];
            Painter::new(&backdrop).program(&mut cells);
            assert_eq!(cells[0].bg, packed(backdrop.background));
            let shown = backdrop.shown(cells[0].fg).unwrap();
            let contrast = shown.contrast_ratio(backdrop.background);
            assert!(contrast >= enough, "{theme}: {colour:?} has {contrast:.2}");
        }
    }
}

#[test]
fn readable_colours_stay_and_white_becomes_the_text() {
    let paint = backdrop("liska-light", Some(DARK)).unwrap();
    let painted = |fg: Color| {
        let mut cells = [cell("x", fg, Color::Reset)];
        Painter::new(&paint).program(&mut cells);
        cells[0].fg
    };
    let dark_red = Color::Rgb(160, 20, 20);
    assert_eq!(painted(dark_red), color_to_u32(dark_red));
    assert_eq!(painted(Color::Reset), packed(paint.text));
    assert_eq!(painted(Color::Rgb(255, 255, 255)), packed(paint.text));
    // Yellow stays a yellow: less blue in it than red and green.
    let yellow = paint.shown(painted(Color::Rgb(249, 241, 165))).unwrap();
    assert!(yellow.b < yellow.r && yellow.b < yellow.g, "{yellow:?}");
    // The stronger a grey was, the darker it is now.
    let grey = |value| {
        let shown = paint.shown(painted(Color::Rgb(value, value, value)));
        shown.unwrap().contrast_ratio(paint.background)
    };
    assert!(grey(255) > grey(200) && grey(200) > grey(150));
}

#[test]
fn colours_that_belong_together_stay() {
    let paint = backdrop("solarized-light", Some(DARK)).unwrap();
    let mut cells = [
        cell("x", Color::Rgb(240, 240, 240), Color::Rgb(40, 40, 40)),
        cell("x", Color::White, Color::Blue),
        cell("x", Color::Reset, Color::Rgb(20, 20, 20)),
        cell("▀", Color::Rgb(255, 255, 200), Color::Reset),
    ];
    let before = cells.clone();
    Painter::new(&paint).program(&mut cells);
    assert_eq!(cells[..2], before[..2]);
    // Text that named no colour is not written dark on dark.
    let on = RgbColor {
        r: 20,
        g: 20,
        b: 20,
    };
    assert_eq!(cells[2].bg, before[2].bg);
    assert!(paint.shown(cells[2].fg).unwrap().contrast_ratio(on) >= READABLE);
    // A picture keeps its colours; only what is behind it changes.
    assert_eq!(cells[3].fg, before[3].fg);
    assert_eq!(cells[3].bg, packed(paint.background));
}

#[test]
fn colours_the_terminal_does_not_tell_are_written_out() {
    let blue = || [cell("x", Color::Reset, Color::Indexed(4))];
    let readable = |paint: &Backdrop, cells: &[CellData]| {
        let [fg, bg] = [cells[0].fg, cells[0].bg].map(|colour| paint.shown(colour).unwrap());
        assert!(fg.contrast_ratio(bg) >= READABLE, "{fg:?} on {bg:?}");
    };
    let mut cells = blue();
    let paint = backdrop("solarized-light", Some(DARK)).unwrap();
    Painter::new(&paint).program(&mut cells);
    readable(&paint, &cells);
    assert_eq!(cells[0].bg >> 24, 2, "not left to the terminal");

    // One that says what it has keeps it, whatever it is.
    for shade in [WHITE, DARK] {
        let told = host(Some(DARK)).with_palette_color(4, shade);
        let paint = Backdrop::new(&Palette::solarized_light(), &told).unwrap();
        let mut cells = blue();
        Painter::new(&paint).program(&mut cells);
        assert_eq!(cells[0].bg, color_to_u32(Color::Indexed(4)));
        readable(&paint, &cells);
    }
}
