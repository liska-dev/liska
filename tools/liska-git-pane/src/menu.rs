//! The pane's menus: `… More` and the one a right-click opens. A short list
//! drawn over the pane; arrows, enter, esc, an item's own key, or the mouse.

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use unicode_width::UnicodeWidthStr;

use termide_core::{PanelEvent, ThemeColors};

use crate::press::PaneAction;
use crate::types::GroupKind;
use crate::GitStatusPanel;

pub(crate) struct MenuItem {
    pub label: String,
    /// The key that does the same outside the menu, shown on the right.
    pub key: &'static str,
    pub action: PaneAction,
}

pub(crate) struct Menu {
    pub items: Vec<MenuItem>,
    pub cursor: usize,
    /// Where it opens: its top left corner, or its bottom left one when it
    /// opens upwards from the bar.
    pub at: (u16, u16),
    pub upwards: bool,
    /// Where it was drawn, for the mouse.
    pub area: Rect,
    /// The first item shown, when there are more than fit.
    pub scroll: usize,
}

fn files(n: usize) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{n} files")
    }
}

impl GitStatusPanel {
    /// The `… More` menu, from the bottom of the pane: the remote, the
    /// branch, the stash, then all the files.
    pub(crate) fn open_more_menu(&mut self) {
        let stageable = self.stageable_files().len();
        let staged = self.group(GroupKind::Staged).files.len();
        let mut items = Vec::new();
        let item = |label: &str, key: &'static str, action: PaneAction| MenuItem {
            label: label.to_string(),
            key,
            action,
        };
        let here = !self.viewing_unchecked_branch();
        if here && !self.remotes.is_empty() {
            items.push(item("Remote: sync, pull, push…", "p", PaneAction::Remote));
            items.push(item("Fetch", "f", PaneAction::Fetch));
        }
        items.push(item("Switch branch…", "b", PaneAction::Branches));
        if here {
            items.push(item("Create branch…", "", PaneAction::CreateBranch));
        }
        let tracked =
            !self.staged_files.is_empty() || self.unstaged_files.iter().any(|f| !f.untracked);
        if here && tracked {
            items.push(item("Stash changes", "", PaneAction::Stash));
        }
        if here && self.stash_count > 0 {
            items.push(item("Pop stash", "", PaneAction::PopStash));
            items.push(item("Apply stash", "", PaneAction::ApplyStash));
        }
        match self.stopped {
            Some(crate::remote::Stopped::Merge) => {
                items.push(item("Abort merge", "", PaneAction::AbortMerge))
            }
            Some(crate::remote::Stopped::Rebase) => {
                items.push(item("Abort rebase", "", PaneAction::AbortMerge))
            }
            None => {}
        }
        if stageable > 0 {
            items.push(MenuItem {
                label: format!("Stage all ({stageable})"),
                key: "",
                action: PaneAction::StageAll,
            });
        }
        if staged > 0 {
            items.push(MenuItem {
                label: format!("Unstage all ({staged})"),
                key: "",
                action: PaneAction::UnstageAll,
            });
        }
        if self.has_any_files() {
            items.push(MenuItem {
                label: "Discard all…".into(),
                key: "",
                action: PaneAction::DiscardAll,
            });
            items.push(MenuItem {
                label: "Select all".into(),
                key: "ctrl+a",
                action: PaneAction::SelectAll,
            });
        }
        items.push(MenuItem {
            label: if self.flat {
                "Show as tree"
            } else {
                "Show as list"
            }
            .into(),
            key: "t",
            action: PaneAction::ToggleFlat,
        });
        let any_open = self.groups.iter().any(|g| g.tree.any_open());
        items.push(MenuItem {
            label: if any_open {
                "Fold all folders"
            } else {
                "Open all folders"
            }
            .into(),
            key: "ctrl+o",
            action: PaneAction::ToggleFolds,
        });
        items.push(MenuItem {
            label: "Refresh".into(),
            key: "ctrl+r",
            action: PaneAction::Refresh,
        });
        let bottom = self.files_area.y + self.files_area.height;
        self.menu = Some(Menu {
            items,
            cursor: 0,
            at: (self.files_area.x, bottom),
            upwards: true,
            area: Rect::default(),
            scroll: 0,
        });
    }

    /// The menu of a right-click at (`col`, `row`) on the files.
    pub(crate) fn open_context_menu(&mut self, col: u16, row: u16) {
        let c = self.action_counts();
        let mut items = Vec::new();
        if c.stage > 0 {
            items.push(MenuItem {
                label: format!("Stage {}", files(c.stage)),
                key: "s",
                action: PaneAction::Stage,
            });
        }
        if c.unstage > 0 {
            items.push(MenuItem {
                label: format!("Unstage {}", files(c.unstage)),
                key: "u",
                action: PaneAction::Unstage,
            });
        }
        if c.discard > 0 {
            items.push(MenuItem {
                label: format!("Discard {}", files(c.discard)),
                key: "d",
                action: PaneAction::Discard,
            });
        }
        if c.ignore > 0 {
            items.push(MenuItem {
                label: format!("Add {} to .gitignore", c.ignore),
                key: "i",
                action: PaneAction::Ignore,
            });
        }
        let targets = self.targets().len();
        if targets > 0 {
            items.push(MenuItem {
                label: if targets == 1 {
                    "Open file".into()
                } else {
                    format!("Open {}", files(targets))
                },
                key: "e",
                action: PaneAction::OpenFiles,
            });
        }
        if self.cursor_entry().is_some() {
            items.push(MenuItem {
                label: "Open changes".into(),
                key: "enter",
                action: PaneAction::OpenDiff,
            });
        }
        if targets > 0 {
            items.push(MenuItem {
                label: if targets == 1 {
                    "Copy path".into()
                } else {
                    "Copy paths".into()
                },
                key: "",
                action: PaneAction::CopyPaths,
            });
        }
        if items.is_empty() {
            return;
        }
        self.menu = Some(Menu {
            items,
            cursor: 0,
            at: (col, row.saturating_add(1)),
            upwards: false,
            area: Rect::default(),
            scroll: 0,
        });
    }

    /// A key while a menu is open. `None` when no menu is open.
    pub(crate) fn menu_key(&mut self, key: KeyEvent) -> Option<Vec<PanelEvent>> {
        let menu = self.menu.as_mut()?;
        match key.code {
            KeyCode::Esc => self.menu = None,
            KeyCode::Up => menu.cursor = menu.cursor.saturating_sub(1),
            KeyCode::Down => {
                menu.cursor = (menu.cursor + 1).min(menu.items.len().saturating_sub(1))
            }
            KeyCode::Enter => {
                let action = menu.items.get(menu.cursor).map(|item| item.action);
                self.menu = None;
                return Some(action.map(|a| self.press(a)).unwrap_or_default());
            }
            code => {
                // An item's own key runs it from the menu too.
                let name = match code {
                    KeyCode::Char(c) => c.to_string(),
                    // Backspace discards as `d` does.
                    KeyCode::Backspace => "d".to_string(),
                    _ => String::new(),
                };
                let action = menu
                    .items
                    .iter()
                    .find(|item| !name.is_empty() && item.key == name)
                    .map(|item| item.action);
                if let Some(action) = action {
                    return Some(self.press(action));
                }
            }
        }
        Some(Vec::new())
    }

    /// A mouse event while a menu is open: a click on an item runs it, a
    /// click elsewhere closes the menu. `None` when no menu is open.
    pub(crate) fn menu_mouse(&mut self, event: MouseEvent) -> Option<Vec<PanelEvent>> {
        let menu = self.menu.as_mut()?;
        let inside = |area: Rect| {
            event.column > area.x
                && event.column + 1 < area.x + area.width
                && event.row > area.y
                && event.row + 1 < area.y + area.height
        };
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Down(MouseButton::Right) => {
                if inside(menu.area) {
                    let index = menu.scroll + usize::from(event.row - menu.area.y - 1);
                    let action = menu.items.get(index).map(|item| item.action);
                    self.menu = None;
                    return Some(action.map(|a| self.press(a)).unwrap_or_default());
                }
                self.menu = None;
            }
            MouseEventKind::Moved if inside(menu.area) => {
                menu.cursor = menu.scroll + usize::from(event.row - menu.area.y - 1);
            }
            _ => {}
        }
        Some(Vec::new())
    }

    /// Draw the open menu over everything else, inside `bounds`.
    pub(crate) fn render_menu(&mut self, bounds: Rect, buf: &mut Buffer, theme: &ThemeColors) {
        let accent = self.accent;
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        let inner = menu
            .items
            .iter()
            .map(|item| item.label.width() + item.key.width() + 3)
            .max()
            .unwrap_or(0) as u16;
        let width = (inner + 2).min(bounds.width);
        let height = (menu.items.len() as u16 + 2).min(bounds.height);
        let x = menu.at.0.min(bounds.x + bounds.width - width).max(bounds.x);
        let below = menu.at.1;
        let y = if menu.upwards || below + height > bounds.y + bounds.height {
            below.saturating_sub(height).max(bounds.y)
        } else {
            below
        };
        let area = Rect::new(x, y, width, height);
        menu.area = area;
        // More items than fit: the window follows the cursor.
        let shown = usize::from(height.saturating_sub(2)).max(1);
        if menu.cursor < menu.scroll {
            menu.scroll = menu.cursor;
        } else if menu.cursor >= menu.scroll + shown {
            menu.scroll = menu.cursor + 1 - shown;
        }
        menu.scroll = menu.scroll.min(menu.items.len().saturating_sub(shown));
        let frame = Style::default().fg(accent);
        let plain = Style::default().fg(theme.fg).bg(theme.bg);
        let quiet = Style::default().fg(theme.disabled).bg(theme.bg);
        for dy in 0..height {
            for dx in 0..width {
                buf[(x + dx, y + dy)].set_symbol(" ").set_style(plain);
            }
        }
        let line = "─".repeat(usize::from(width.saturating_sub(2)));
        buf.set_string(x, y, format!("╭{line}╮"), frame);
        buf.set_string(x, y + height - 1, format!("╰{line}╯"), frame);
        let first = menu.scroll;
        for (i, item) in menu
            .items
            .iter()
            .enumerate()
            .skip(first)
            .take(usize::from(height - 2))
        {
            let row = y + 1 + (i - first) as u16;
            buf.set_string(x, row, "│", frame);
            buf.set_string(x + width - 1, row, "│", frame);
            let hot = i == menu.cursor;
            let (style, key_style) = if hot {
                (theme.cursor_row(), theme.cursor_row())
            } else {
                (plain, quiet)
            };
            let room = usize::from(width.saturating_sub(2));
            let gap = room.saturating_sub(item.label.width() + item.key.width() + 2);
            let text = format!(" {}{}", item.label, " ".repeat(gap));
            buf.set_string(x + 1, row, &text, style);
            buf.set_string(
                x + 1 + text.width() as u16,
                row,
                format!("{} ", item.key),
                key_style,
            );
        }
    }
}
