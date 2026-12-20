//! One look for every tool (SPEC 6.2, CORE_CONTRACT.md "Theme and keys"):
//! the colours of Liska's own config file, as a termide `Theme`.
//!
//! The core names its config file in `LISKA_CONFIG_PATH`. From it this reads
//! what the core reads for its palette:
//!
//! ```toml
//! [theme]
//! name = "tokyo-night"     # one of Liska's built-in themes
//! auto_switch = false      # with it: dark_name / light_name
//! [theme.custom]           # single colours over the named theme
//! accent = "#f5c2e7"
//! [theme.custom.dark]      # and per appearance, with auto_switch
//! [ui]
//! accent = "cyan"          # the older spelling of theme.custom.accent
//! ```
//!
//! and maps Liska's palette onto the eleven colours termide panels draw
//! with ([`to_theme`]). Without the variable or the file there is no theme
//! here and the host keeps termide's default. A file that cannot be read as
//! TOML gives no theme either, and a warning for the footer; so does an
//! unknown theme name, which falls back as it does in the core. A colour
//! that cannot be read keeps the named theme's.
//!
//! Key bindings are not read: Liska's `[keys]` are the multiplexer's own
//! (prefix, panes, tabs) and name nothing a tool does. Tools keep termide's
//! default keys.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ratatui::style::Color as C;
use termide_theme::Theme;

/// Whether the terminal Liska runs in is light or dark; chooses between
/// `dark_name` and `light_name` when the config asks for `auto_switch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

/// What the config file gave.
#[derive(Debug, Default)]
pub struct Look {
    /// `None`: keep the host's default theme.
    pub theme: Option<Theme>,
    /// One line for the footer when the file could not be used as written.
    pub warning: Option<String>,
}

/// The tokens of Liska's palette the mapping uses, in [`PALETTES`] order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub accent: C,
    pub panel_bg: C,
    pub selection_bg: C,
    pub surface0: C,
    pub surface1: C,
    pub overlay0: C,
    pub text: C,
    pub green: C,
    pub yellow: C,
    pub red: C,
}

const fn rgb(r: u8, g: u8, b: u8) -> C {
    C::Rgb(r, g, b)
}

/// Liska's built-in themes (`Palette::*` in the core's `src/app/state.rs`):
/// accent, panel_bg, selection_bg, surface0, surface1, overlay0, text,
/// green, yellow, red. Keep in step with the core.
#[rustfmt::skip]
const PALETTES: &[(&str, [C; 10])] = &[
    ("liska", [rgb(219, 139, 67), rgb(24, 24, 24), rgb(74, 47, 29), rgb(45, 44, 44), rgb(65, 58, 49), rgb(182, 154, 114), rgb(233, 232, 219), rgb(157, 191, 115), rgb(240, 208, 112), rgb(244, 122, 122)]),
    ("liska-light", [rgb(160, 74, 24), rgb(246, 246, 245), rgb(240, 223, 192), rgb(223, 223, 218), rgb(204, 204, 200), rgb(110, 74, 46), rgb(32, 32, 32), rgb(70, 105, 28), rgb(125, 86, 0), rgb(179, 36, 63)]),
    ("catppuccin", [rgb(137, 180, 250), rgb(24, 24, 37), rgb(49, 50, 68), rgb(49, 50, 68), rgb(69, 71, 90), rgb(130, 135, 159), rgb(205, 214, 244), rgb(166, 227, 161), rgb(249, 226, 175), rgb(243, 139, 168)]),
    ("catppuccin-latte", [rgb(30, 102, 245), rgb(239, 241, 245), rgb(189, 208, 245), rgb(204, 208, 218), rgb(188, 192, 204), rgb(99, 102, 126), rgb(76, 79, 105), rgb(64, 160, 43), rgb(223, 142, 29), rgb(210, 15, 57)]),
    ("terminal", [C::Blue, C::Reset, C::Reset, C::Reset, C::DarkGray, C::Gray, C::Reset, C::Green, C::Yellow, C::LightRed]),
    ("tokyo-night", [rgb(122, 162, 247), rgb(26, 27, 38), rgb(45, 54, 80), rgb(36, 40, 59), rgb(65, 72, 104), rgb(132, 141, 183), rgb(192, 202, 245), rgb(158, 206, 106), rgb(224, 175, 104), rgb(247, 118, 142)]),
    ("tokyo-night-day", [rgb(46, 125, 233), rgb(225, 226, 231), rgb(182, 202, 231), rgb(196, 200, 218), rgb(168, 174, 203), rgb(85, 113, 187), rgb(55, 96, 191), rgb(88, 117, 57), rgb(140, 108, 62), rgb(245, 42, 101)]),
    ("dracula", [rgb(189, 147, 249), rgb(40, 42, 54), rgb(70, 63, 93), rgb(68, 71, 90), rgb(98, 114, 164), rgb(160, 169, 196), rgb(248, 248, 242), rgb(80, 250, 123), rgb(241, 250, 140), rgb(255, 85, 85)]),
    ("nord", [rgb(136, 192, 208), rgb(46, 52, 64), rgb(64, 80, 93), rgb(59, 66, 82), rgb(67, 76, 94), rgb(185, 190, 200), rgb(236, 239, 244), rgb(163, 190, 140), rgb(235, 203, 139), rgb(191, 97, 106)]),
    ("gruvbox", [rgb(215, 153, 33), rgb(40, 40, 40), rgb(75, 63, 39), rgb(60, 56, 54), rgb(80, 73, 69), rgb(167, 152, 131), rgb(235, 219, 178), rgb(184, 187, 38), rgb(250, 189, 47), rgb(251, 73, 52)]),
    ("gruvbox-light", [rgb(7, 102, 120), rgb(251, 241, 199), rgb(235, 219, 178), rgb(235, 219, 178), rgb(213, 196, 161), rgb(109, 99, 89), rgb(60, 56, 54), rgb(121, 116, 14), rgb(181, 118, 20), rgb(157, 0, 6)]),
    ("one-dark", [rgb(97, 175, 239), rgb(40, 44, 52), rgb(51, 70, 89), rgb(44, 49, 58), rgb(62, 68, 81), rgb(152, 159, 172), rgb(171, 178, 191), rgb(152, 195, 121), rgb(229, 192, 123), rgb(224, 108, 117)]),
    ("one-light", [rgb(64, 120, 242), rgb(250, 250, 250), rgb(205, 219, 248), rgb(240, 240, 241), rgb(229, 229, 230), rgb(92, 94, 101), rgb(56, 58, 66), rgb(80, 161, 79), rgb(193, 132, 1), rgb(228, 86, 73)]),
    ("solarized", [rgb(38, 139, 210), rgb(0, 43, 54), rgb(8, 62, 85), rgb(7, 54, 66), rgb(88, 110, 117), rgb(127, 144, 146), rgb(147, 161, 161), rgb(133, 153, 0), rgb(181, 137, 0), rgb(220, 50, 47)]),
    ("solarized-light", [rgb(38, 139, 210), rgb(253, 246, 227), rgb(201, 220, 223), rgb(238, 232, 213), rgb(147, 161, 161), rgb(120, 139, 143), rgb(101, 123, 131), rgb(133, 153, 0), rgb(181, 137, 0), rgb(220, 50, 47)]),
    ("kanagawa", [rgb(126, 156, 216), rgb(31, 31, 40), rgb(50, 56, 75), rgb(42, 42, 55), rgb(54, 54, 70), rgb(165, 162, 144), rgb(220, 215, 186), rgb(118, 148, 106), rgb(192, 163, 110), rgb(195, 64, 67)]),
    ("kanagawa-lotus", [rgb(77, 105, 155), rgb(242, 236, 188), rgb(220, 213, 172), rgb(220, 213, 172), rgb(201, 203, 209), rgb(99, 98, 114), rgb(84, 84, 100), rgb(111, 137, 78), rgb(119, 113, 63), rgb(200, 64, 83)]),
    ("rose-pine", [rgb(196, 167, 231), rgb(25, 23, 36), rgb(59, 52, 75), rgb(31, 29, 46), rgb(38, 35, 58), rgb(143, 140, 166), rgb(224, 222, 244), rgb(49, 116, 143), rgb(246, 193, 119), rgb(235, 111, 146)]),
    ("rose-pine-dawn", [rgb(144, 122, 169), rgb(250, 244, 237), rgb(242, 233, 225), rgb(242, 233, 225), rgb(255, 250, 243), rgb(95, 91, 118), rgb(70, 66, 97), rgb(40, 105, 131), rgb(234, 157, 52), rgb(180, 99, 122)]),
    ("vesper", [rgb(255, 199, 153), rgb(26, 26, 26), rgb(35, 35, 35), rgb(35, 35, 35), rgb(40, 40, 40), rgb(133, 133, 133), rgb(255, 255, 255), rgb(153, 255, 228), rgb(255, 199, 153), rgb(255, 128, 128)]),
];

/// The core's `canonical_theme_name`.
fn canonical(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase().replace([' ', '_'], "-");
    let name = match name.as_str() {
        "liska-dark" => "liska",
        "catppuccin-mocha" => "catppuccin",
        "latte" | "light" => "catppuccin-latte",
        "tokyonight" => "tokyo-night",
        "tokyo-day" | "tokyonight-day" => "tokyo-night-day",
        "gruvbox-dark" => "gruvbox",
        "onedark" => "one-dark",
        "onelight" => "one-light",
        "solarized-dark" => "solarized",
        "lotus" => "kanagawa-lotus",
        "rosepine" => "rose-pine",
        "rosepine-dawn" | "dawn" => "rose-pine-dawn",
        other => other,
    };
    PALETTES.iter().map(|(n, _)| *n).find(|n| *n == name)
}

/// One of Liska's built-in palettes, by any name the core accepts.
pub fn palette(name: &str) -> Option<Palette> {
    let name = canonical(name)?;
    let (_, c) = PALETTES.iter().find(|(n, _)| *n == name)?;
    Some(Palette {
        accent: c[0],
        panel_bg: c[1],
        selection_bg: c[2],
        surface0: c[3],
        surface1: c[4],
        overlay0: c[5],
        text: c[6],
        green: c[7],
        yellow: c[8],
        red: c[9],
    })
}

/// The dark and light themes that go with `name` when `dark_name` and
/// `light_name` are not set, as in the core.
fn siblings(name: &str) -> (&'static str, &'static str) {
    match canonical(name) {
        Some("tokyo-night" | "tokyo-night-day") => ("tokyo-night", "tokyo-night-day"),
        Some("gruvbox" | "gruvbox-light") => ("gruvbox", "gruvbox-light"),
        Some("one-dark" | "one-light") => ("one-dark", "one-light"),
        Some("solarized" | "solarized-light") => ("solarized", "solarized-light"),
        Some("kanagawa" | "kanagawa-lotus") => ("kanagawa", "kanagawa-lotus"),
        Some("rose-pine" | "rose-pine-dawn") => ("rose-pine", "rose-pine-dawn"),
        Some("catppuccin" | "catppuccin-latte") => ("catppuccin", "catppuccin-latte"),
        None | Some("liska" | "liska-light") => ("liska", "liska-light"),
        // A theme without a sibling serves both.
        Some(name) => (name, name),
    }
}

/// A colour as Liska's config spells them: `#rrggbb`, `#rgb`, `rgb(r,g,b)`,
/// a name, or `reset`. `None` when it is none of those.
pub fn parse_color(text: &str) -> Option<C> {
    let s = text.trim().to_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if !hex.is_ascii() {
            return None;
        }
        let part = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        return match hex.len() {
            6 => Some(C::Rgb(part(0, 2)?, part(2, 2)?, part(4, 2)?)),
            3 => Some(C::Rgb(part(0, 1)? * 17, part(1, 1)? * 17, part(2, 1)? * 17)),
            _ => None,
        };
    }
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let mut parts = inner.split(',').map(|p| p.trim().parse::<u8>());
        let color = C::Rgb(
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        );
        return parts.next().is_none().then_some(color);
    }
    Some(match s.as_str() {
        "reset" | "default" | "none" | "transparent" => C::Reset,
        "black" => C::Black,
        "red" => C::Red,
        "green" => C::Green,
        "yellow" => C::Yellow,
        "blue" => C::Blue,
        "magenta" | "purple" => C::Magenta,
        "cyan" => C::Cyan,
        "white" => C::White,
        "gray" | "grey" => C::Gray,
        "darkgray" | "darkgrey" => C::DarkGray,
        "lightred" => C::LightRed,
        "lightgreen" => C::LightGreen,
        "lightyellow" => C::LightYellow,
        "lightblue" => C::LightBlue,
        "lightmagenta" => C::LightMagenta,
        "lightcyan" => C::LightCyan,
        _ => return None,
    })
}

/// Lay the colours set in one `[theme.custom]` table over `palette`.
fn overlay(palette: &mut Palette, table: &toml::Table) {
    let slots: [(&str, &mut C); 10] = [
        ("accent", &mut palette.accent),
        ("panel_bg", &mut palette.panel_bg),
        ("selection_bg", &mut palette.selection_bg),
        ("surface0", &mut palette.surface0),
        ("surface1", &mut palette.surface1),
        ("overlay0", &mut palette.overlay0),
        ("text", &mut palette.text),
        ("green", &mut palette.green),
        ("yellow", &mut palette.yellow),
        ("red", &mut palette.red),
    ];
    for (key, slot) in slots {
        if let Some(color) = table
            .get(key)
            .and_then(|v| v.as_str())
            .and_then(parse_color)
        {
            *slot = color;
        }
    }
}

/// Liska's palette as the colours termide panels draw with:
///
/// | termide `Theme` | Liska palette |
/// |---|---|
/// | `bg` | `panel_bg` |
/// | `fg`, `selected_fg` | `text` |
/// | `accented_bg` (cursor line, bars) | `surface0` |
/// | `accented_fg` (border, title, marks) | `accent` |
/// | `selected_bg` | `selection_bg`, or `surface1` when that is unset |
/// | `disabled` | `overlay0` |
/// | `success`, `warning`, `error` | `green`, `yellow`, `red` |
pub fn to_theme(palette: &Palette) -> Theme {
    let selected_bg = match palette.selection_bg {
        // The `terminal` theme leaves it to the terminal; a selection must
        // still show.
        C::Reset => palette.surface1,
        color => color,
    };
    Theme {
        name: "liska",
        bg: palette.panel_bg,
        fg: palette.text,
        accented_bg: palette.surface0,
        accented_fg: palette.accent,
        selected_bg,
        selected_fg: palette.text,
        disabled: palette.overlay0,
        success: palette.green,
        warning: palette.yellow,
        error: palette.red,
        // Told from the background, as termide does for its own themes.
        is_light: None,
    }
}

/// The theme a config file's text asks for. `Err` when it is not TOML.
/// The second value is a warning about a theme name that is not known.
pub fn from_text(
    text: &str,
    appearance: Option<Appearance>,
) -> Result<(Theme, Option<String>), String> {
    let config: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        // The first line says what and where; the rest quotes the file.
        e.to_string().lines().next().unwrap_or_default().to_string()
    })?;
    let table = |parent: Option<&toml::Table>, key: &str| -> Option<toml::Table> {
        parent?.get(key)?.as_table().cloned()
    };
    let theme = table(Some(&config), "theme");
    let text_of =
        |key: &str| -> Option<String> { Some(theme.as_ref()?.get(key)?.as_str()?.to_string()) };
    let manual = text_of("name").unwrap_or_else(|| "liska".to_string());
    let auto = theme
        .as_ref()
        .and_then(|t| t.get("auto_switch"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let custom = table(theme.as_ref(), "custom");

    // As the core: without `auto_switch` the named theme; with it the dark
    // or light one, dark when the appearance is not known.
    let (name, fallback, mode) = if auto {
        let (dark, light) = siblings(&manual);
        match appearance.unwrap_or(Appearance::Dark) {
            Appearance::Dark => (
                text_of("dark_name").unwrap_or_else(|| dark.to_string()),
                "liska",
                table(custom.as_ref(), "dark"),
            ),
            Appearance::Light => (
                text_of("light_name").unwrap_or_else(|| light.to_string()),
                "liska-light",
                table(custom.as_ref(), "light"),
            ),
        }
    } else {
        (manual, "liska", None)
    };
    let mut warning = None;
    let mut colors = palette(&name).unwrap_or_else(|| {
        warning = Some(format!("unknown theme {name:?}; using {fallback}"));
        palette(fallback).expect("the fallback themes are built in")
    });
    if let Some(custom) = &custom {
        overlay(&mut colors, custom);
    }
    // `[ui] accent` is the older way to set the accent; "cyan" is its
    // default and means "not set".
    let has_custom_accent = custom.as_ref().is_some_and(|c| c.contains_key("accent"));
    if !has_custom_accent {
        let legacy = table(Some(&config), "ui")
            .and_then(|ui| Some(ui.get("accent")?.as_str()?.to_string()))
            .filter(|accent| accent != "cyan")
            .and_then(|accent| parse_color(&accent));
        if let Some(accent) = legacy {
            colors.accent = accent;
        }
    }
    if let Some(mode) = &mode {
        overlay(&mut colors, mode);
    }
    Ok((to_theme(&colors), warning))
}

/// The look a config file gives. A file that is not there gives nothing; one
/// that cannot be read or parsed gives a warning and nothing else.
pub fn from_path(path: &Path, appearance: Option<Appearance>) -> Look {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Look::default(),
        Err(e) => {
            return Look {
                theme: None,
                warning: Some(format!("config not read ({e}); default colours")),
            }
        }
    };
    match from_text(&text, appearance) {
        Ok((theme, warning)) => Look {
            theme: Some(theme),
            warning,
        },
        Err(e) => Look {
            theme: None,
            warning: Some(format!("config not understood ({e}); default colours")),
        },
    }
}

/// How often an open tool looks whether the config file has changed. For a
/// previewed theme it looks on every tick.
const CHECK_EVERY: Duration = Duration::from_millis(250);

/// Size and modification time: enough to notice a change without reading.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Liska's config file, which an open tool keeps an eye on: choosing another
/// theme in Liska's settings writes it there. While somebody only looks at a
/// theme, its name is in a file of its own.
pub struct ConfigFile {
    path: PathBuf,
    preview: Option<PathBuf>,
    appearance: Option<Appearance>,
    stamp: Stamp,
    preview_stamp: Stamp,
    checked: Instant,
}

impl ConfigFile {
    pub fn new(path: PathBuf, preview: Option<PathBuf>, appearance: Option<Appearance>) -> Self {
        Self {
            path,
            preview,
            appearance,
            stamp: None,
            preview_stamp: None,
            checked: Instant::now(),
        }
    }

    /// The files named by `LISKA_CONFIG_PATH` and `LISKA_THEME_PREVIEW_PATH`.
    /// `LISKA_APPEARANCE=light|dark`, when the core sets it, picks the side of
    /// an `auto_switch` theme.
    pub fn from_env() -> Option<Self> {
        let path = |name| std::env::var_os(name).filter(|path| !path.is_empty());
        let appearance = match std::env::var("LISKA_APPEARANCE").as_deref() {
            Ok("light") => Some(Appearance::Light),
            Ok("dark") => Some(Appearance::Dark),
            _ => None,
        };
        let preview = path("LISKA_THEME_PREVIEW_PATH").map(PathBuf::from);
        Some(Self::new(
            path("LISKA_CONFIG_PATH")?.into(),
            preview,
            appearance,
        ))
    }

    fn preview_stamp_now(&self) -> Stamp {
        self.preview.as_deref().and_then(stamp)
    }

    /// The look the files give now.
    pub fn read(&mut self) -> Look {
        // Before reading: what is written meanwhile is then seen next time.
        self.stamp = stamp(&self.path);
        self.preview_stamp = self.preview_stamp_now();
        let preview = self
            .preview
            .as_deref()
            .filter(|_| self.preview_stamp.is_some());
        match preview.and_then(|path| std::fs::read_to_string(path).ok()) {
            Some(name) => self.previewed(name.trim()),
            None => from_path(&self.path, self.appearance),
        }
    }

    /// A theme by name, with the colours that the config lays over every one.
    fn previewed(&self, name: &str) -> Look {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let mut config = text.parse::<toml::Table>().unwrap_or_default();
        let theme = config
            .entry("theme")
            .or_insert_with(|| toml::Table::new().into());
        if let Some(theme) = theme.as_table_mut() {
            theme.insert("name".into(), name.into());
            theme.insert("auto_switch".into(), false.into());
        }
        Look {
            theme: from_text(&config.to_string(), self.appearance)
                .ok()
                .map(|(theme, _)| theme),
            warning: None,
        }
    }

    /// The theme when it can have changed since it was last read. Nothing when
    /// the config has none, as a file that is gone, half written or not TOML:
    /// the core keeps its colours then too, and says why. Cheap: meant to be
    /// called on every tick.
    pub fn changed(&mut self) -> Option<Theme> {
        if self.preview_stamp_now() == self.preview_stamp && self.checked.elapsed() < CHECK_EVERY {
            return None;
        }
        self.changed_now()
    }

    /// As [`ConfigFile::changed`], however short ago the last look was.
    pub fn changed_now(&mut self) -> Option<Theme> {
        self.checked = Instant::now();
        let previewed = self.preview_stamp;
        if self.preview_stamp_now() == previewed && stamp(&self.path) == self.stamp {
            return None;
        }
        let theme = self.read().theme;
        if theme.is_none() && previewed.is_some() && self.preview_stamp.is_none() {
            // Back from a preview without a config that can be read: as the
            // core, with the theme it starts with.
            return from_text("", self.appearance).ok().map(|(theme, _)| theme);
        }
        theme
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(text: &str) -> Theme {
        from_text(text, None).unwrap().0
    }

    #[test]
    fn an_empty_config_is_liskas_default_theme() {
        let t = theme("");
        assert_eq!(t.bg, PALETTES[0].1[1]);
        assert_eq!(t.fg, PALETTES[0].1[6]);
        assert_eq!(t.accented_fg, PALETTES[0].1[0]);
        assert_eq!(t.accented_bg, PALETTES[0].1[3]);
        assert_eq!(t.selected_bg, PALETTES[0].1[2]);
        assert_eq!(t.selected_fg, t.fg);
        assert_eq!(t.disabled, PALETTES[0].1[5]);
        assert_eq!(t.success, PALETTES[0].1[7]);
        assert_eq!(t.warning, PALETTES[0].1[8]);
        assert_eq!(t.error, PALETTES[0].1[9]);
        assert!(!t.is_light_theme());
        assert_eq!(theme("[theme]\nname = \"liska\"\n"), t);
        // Other sections of the core's config are not this module's business.
        assert_eq!(
            theme("[keys]\nprefix = \"ctrl+b\"\n[ui]\nsidebar_width = 26\n"),
            t
        );
    }

    #[test]
    fn a_named_theme_is_mapped_by_any_name_the_core_accepts() {
        let t = theme("[theme]\nname = \"tokyo-night\"\n");
        assert_eq!(t.bg, rgb(26, 27, 38));
        assert_eq!(t.accented_fg, rgb(122, 162, 247));
        assert_eq!(theme("[theme]\nname = \"Tokyo_Night\"\n"), t);
        assert_eq!(theme("[theme]\nname = \"tokyonight\"\n"), t);
        let light = theme("[theme]\nname = \"latte\"\n");
        assert_eq!(light.bg, rgb(239, 241, 245));
        assert!(light.is_light_theme());
    }

    #[test]
    fn every_built_in_theme_resolves() {
        for (name, _) in PALETTES {
            assert!(palette(name).is_some(), "{name}");
        }
        assert_eq!(PALETTES.len(), 20);
    }

    #[test]
    fn custom_colours_go_over_the_named_theme() {
        let t = theme(
            "[theme]\nname = \"nord\"\n[theme.custom]\naccent = \"#f5c2e7\"\n\
             panel_bg = \"rgb(1, 2, 3)\"\nred = \"lightred\"\ntext = \"#fff\"\n",
        );
        assert_eq!(t.accented_fg, rgb(0xf5, 0xc2, 0xe7));
        assert_eq!(t.bg, rgb(1, 2, 3));
        assert_eq!(t.error, C::LightRed);
        assert_eq!(t.fg, rgb(255, 255, 255));
        // What is not set stays nord's.
        assert_eq!(t.success, rgb(163, 190, 140));
    }

    #[test]
    fn a_colour_that_cannot_be_read_keeps_the_themes() {
        let t = theme("[theme.custom]\naccent = \"#12345\"\ngreen = 7\nred = \"rgb(1,2)\"\n");
        assert_eq!(t, theme(""));
        assert_eq!(parse_color("#ééé"), None);
        assert_eq!(parse_color("nonsense"), None);
        assert_eq!(parse_color(" Reset "), Some(C::Reset));
    }

    #[test]
    fn the_older_ui_accent_is_read_unless_a_custom_accent_is_set() {
        let t = theme("[ui]\naccent = \"#010203\"\n");
        assert_eq!(t.accented_fg, rgb(1, 2, 3));
        // "cyan" is that setting's default: not a choice.
        assert_eq!(theme("[ui]\naccent = \"cyan\"\n"), theme(""));
        let t = theme("[ui]\naccent = \"#010203\"\n[theme.custom]\naccent = \"#040506\"\n");
        assert_eq!(t.accented_fg, rgb(4, 5, 6));
    }

    #[test]
    fn auto_switch_follows_the_appearance_and_is_dark_without_one() {
        let text = "[theme]\nname = \"gruvbox\"\nauto_switch = true\n\
                    [theme.custom.light]\naccent = \"#010203\"\n\
                    [theme.custom.dark]\naccent = \"#040506\"\n";
        let dark = from_text(text, Some(Appearance::Dark)).unwrap().0;
        assert_eq!(dark.bg, rgb(40, 40, 40));
        assert_eq!(dark.accented_fg, rgb(4, 5, 6));
        assert_eq!(from_text(text, None).unwrap().0, dark);
        let light = from_text(text, Some(Appearance::Light)).unwrap().0;
        assert_eq!(light.bg, rgb(251, 241, 199));
        assert_eq!(light.accented_fg, rgb(1, 2, 3));
        // Named sides win over the siblings of `name`.
        let text =
            "[theme]\nauto_switch = true\ndark_name = \"dracula\"\nlight_name = \"one-light\"\n";
        assert_eq!(from_text(text, None).unwrap().0.bg, rgb(40, 42, 54));
        let light = from_text(text, Some(Appearance::Light)).unwrap().0;
        assert_eq!(light.bg, rgb(250, 250, 250));
        // Without auto_switch the sides are not looked at.
        let text = "[theme]\nname = \"nord\"\ndark_name = \"dracula\"\n";
        assert_eq!(theme(text).bg, rgb(46, 52, 64));
    }

    #[test]
    fn the_terminal_theme_leaves_colours_to_the_terminal_but_shows_selections() {
        let t = theme("[theme]\nname = \"terminal\"\n");
        assert_eq!(t.bg, C::Reset);
        assert_eq!(t.fg, C::Reset);
        assert_eq!(t.selected_bg, C::DarkGray);
        assert_eq!(t.accented_fg, C::Blue);
    }

    #[test]
    fn an_unknown_theme_name_falls_back_with_a_warning() {
        let (t, warning) = from_text("[theme]\nname = \"catppucin\"\n", None).unwrap();
        assert_eq!(t, theme(""));
        assert_eq!(
            warning.as_deref(),
            Some("unknown theme \"catppucin\"; using liska")
        );
        assert!(from_text("", None).unwrap().1.is_none());
    }

    #[test]
    fn a_file_that_is_not_toml_gives_no_theme_and_one_warning() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[theme\nname = \n").unwrap();
        let look = from_path(&path, None);
        assert!(look.theme.is_none());
        let warning = look.warning.unwrap();
        assert!(warning.starts_with("config not understood ("), "{warning}");
        assert!(!warning.contains('\n'));

        std::fs::write(&path, "[theme]\nname = \"dracula\"\n").unwrap();
        let look = from_path(&path, None);
        assert_eq!(look.theme.unwrap().bg, rgb(40, 42, 54));
        assert!(look.warning.is_none());
    }

    #[test]
    fn a_missing_file_gives_nothing_and_says_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let look = from_path(&dir.path().join("none.toml"), None);
        assert!(look.theme.is_none() && look.warning.is_none());
        // A folder in the file's place is an error, not a crash.
        let look = from_path(dir.path(), None);
        assert!(look.theme.is_none());
        assert!(look.warning.unwrap().starts_with("config not read ("));
    }
}
