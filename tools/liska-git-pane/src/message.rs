//! The commit message box at the top of the pane, with `[√ Commit ▾]`
//! beside it, as VS Code's Source Control has it.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthStr;

use termide_core::{PanelEvent, ThemeColors};
use termide_modal::{ActiveModal, ConfirmModal};
use termide_ui::TextArea;

use crate::marks::PaneRequest;
use crate::menu::{Menu, MenuItem};
use crate::press::PaneAction;
use crate::types::{GroupKind, Section};
use crate::GitStatusPanel;

/// The most lines of text the box grows to.
const MAX_LINES: usize = 5;
/// The button beside the box; its last three columns are the `▾` part.
const BUTTON: &str = "[√ Commit ▾]";
/// Below this the button has no room beside the box: the keys and the bar
/// commit.
const BUTTON_MIN_WIDTH: u16 = 34;

#[derive(Default)]
pub(crate) struct MessageBox {
    pub text: TextArea,
    /// The button has the keyboard (tab from the text).
    pub on_button: bool,
    /// Earlier messages, the newest first: this pane's commits, then the
    /// repository's last ones.
    pub history: Vec<String>,
    /// Which of them `↑` shows now.
    pub recall: Option<usize>,
    /// Where it was drawn, for the mouse: the box, `[√ Commit` and ` ▾]`.
    pub area: Rect,
    pub button: Rect,
    pub arrow: Rect,
}

/// What a commit takes, worked out before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitPlan {
    /// The working copy.
    pub repo: PathBuf,
    /// The message; `None` keeps the amended commit's own.
    pub message: Option<String>,
    /// Files to stage first: nothing was staged, and the user agreed.
    pub stage: Vec<PathBuf>,
    pub amend: bool,
    /// Push or sync once the commit is made.
    pub then: Option<crate::remote::RemoteOp>,
}

fn files(n: usize) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{n} files")
    }
}

impl GitStatusPanel {
    /// Whether the message box has the keyboard.
    pub fn writing_message(&self) -> bool {
        self.current_section == Section::Message
    }

    /// The message box takes the keyboard.
    pub(crate) fn start_writing(&mut self) {
        self.current_section = Section::Message;
        self.message.on_button = false;
        self.menu = None;
    }

    /// The files take the keyboard again; the message stays as written.
    pub(crate) fn stop_writing(&mut self) {
        self.message.on_button = false;
        self.current_section = if self.has_any_files() {
            Section::Files
        } else {
            Section::BranchSelector
        };
    }

    /// The text as it stands.
    pub fn message_text(&self) -> String {
        self.message.text.text()
    }

    /// Rows the box takes: its text, one to five lines, and its frame.
    pub(crate) fn message_height(&self) -> u16 {
        self.message.text.line_count().clamp(1, MAX_LINES) as u16 + 2
    }

    /// A key while the box has the keyboard.
    pub(crate) fn message_key(&mut self, key: KeyEvent) -> Vec<PanelEvent> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let message = &mut self.message;
        match key.code {
            KeyCode::Esc => self.stop_writing(),
            KeyCode::Enter if ctrl => self.commit_message(false),
            KeyCode::Tab if message.on_button => self.stop_writing(),
            KeyCode::Tab => message.on_button = true,
            KeyCode::BackTab if message.on_button => message.on_button = false,
            KeyCode::BackTab => self.current_section = Section::BranchSelector,
            KeyCode::Enter if message.on_button => self.commit_message(false),
            KeyCode::Down | KeyCode::Char(' ') if message.on_button => self.open_commit_menu(),
            _ if message.on_button && !matches!(key.code, KeyCode::Char(_)) => {}
            KeyCode::Up if message.text.is_empty() || message.recall.is_some() => self.recall(true),
            KeyCode::Down if message.recall.is_some() => self.recall(false),
            _ => {
                // Typing on the button goes back to the text.
                message.on_button = false;
                message.recall = None;
                if key.code == KeyCode::Enter {
                    message.text.insert_newline();
                } else {
                    termide_ui::edit_text_area(&mut message.text, key);
                }
                message.text.ensure_cursor_visible(MAX_LINES);
            }
        }
        Vec::new()
    }

    /// Text pasted while the box has the keyboard.
    pub(crate) fn paste_into_message(&mut self, text: &str) {
        self.message.recall = None;
        self.message.text.insert_str(text);
        self.message.text.ensure_cursor_visible(MAX_LINES);
    }

    /// `↑`: an earlier message (`older`), or a later one; past the newest,
    /// the box is empty again.
    fn recall(&mut self, older: bool) {
        if self.message.history.is_empty() {
            if let Some(dir) = self.work_dir() {
                self.message.history = crate::ops::recent_messages(&dir, 10);
            }
        }
        let message = &mut self.message;
        let next = match (message.recall, older) {
            (None, true) => Some(0),
            (Some(i), true) => Some((i + 1).min(message.history.len().saturating_sub(1))),
            (Some(0), false) | (None, false) => None,
            (Some(i), false) => Some(i - 1),
        };
        let Some(text) = next.and_then(|i| message.history.get(i)) else {
            message.recall = None;
            message.text = TextArea::new();
            return;
        };
        message.text = TextArea::with_text(text);
        message.text.move_to_end();
        message.recall = next;
    }

    /// A commit finished with `message`: the box empties if it still holds
    /// it, and `↑` brings it back.
    pub fn committed(&mut self, message: &str) {
        if self.message.text.text().trim() == message.trim() {
            self.message.text = TextArea::new();
        }
        self.message.recall = None;
        self.message.history.retain(|m| m != message);
        self.message.history.insert(0, message.to_string());
    }

    /// Commit what is staged with the box's message; when nothing is staged,
    /// ask before staging the selected files, or all the changes. `amend`
    /// changes the last commit instead, after a warning when it is pushed.
    pub fn commit_message(&mut self, amend: bool) {
        self.menu = None;
        let then = self.commit_then.take();
        let Some(repo) = self.work_dir() else {
            return;
        };
        let text = self.message.text.text().trim_end().to_string();
        if amend {
            let plan = CommitPlan {
                repo,
                message: (!text.trim().is_empty()).then_some(text),
                stage: Vec::new(),
                amend: true,
                then,
            };
            match crate::ops::upstream_holding_head(&plan.repo) {
                Some(upstream) => {
                    let question = format!(
                        "This commit is on {upstream} already. After amending it, a normal \
                         push will be refused.\n\nAmend it anyway?"
                    );
                    let modal = ConfirmModal::new("Amend last commit", &question);
                    self.modal_request = Some((
                        PaneRequest::Commit(Box::new(plan)),
                        ActiveModal::Confirm(Box::new(modal)),
                    ));
                }
                None => self.pending_commit = Some(plan),
            }
            return;
        }
        if text.trim().is_empty() {
            self.status_message = Some(("Write a message first".into(), false));
            self.start_writing();
            return;
        }
        if !self.group(GroupKind::Staged).files.is_empty() {
            self.pending_commit = Some(CommitPlan {
                repo,
                message: Some(text),
                stage: Vec::new(),
                amend: false,
                then,
            });
            return;
        }
        // Nothing is staged: VS Code's smart commit, after asking. Conflicts
        // are not taken: staging one says it is resolved.
        let kinds = [GroupKind::Changes, GroupKind::Untracked];
        let (stage, what) = if self.has_marks() {
            let stage = self.target_paths(&kinds);
            let what = format!("the {} selected", files(stage.len()));
            (stage, what)
        } else {
            let stage: Vec<PathBuf> = kinds
                .iter()
                .flat_map(|kind| self.group(*kind).files.iter().map(|f| f.path.clone()))
                .collect();
            let what = match stage.len() {
                1 => "the 1 change".to_string(),
                n => format!("all {n} changes"),
            };
            (stage, what)
        };
        if stage.is_empty() {
            self.status_message = Some(("Nothing to commit".into(), false));
            return;
        }
        let question = format!("Nothing is staged.\n\nStage {what} and commit?");
        let modal = ConfirmModal::new("Commit", &question);
        self.modal_request = Some((
            PaneRequest::Commit(Box::new(CommitPlan {
                repo,
                message: Some(text),
                stage,
                amend: false,
                then,
            })),
            ActiveModal::Confirm(Box::new(modal)),
        ));
    }

    /// A commit ready to run, for the host: [`Self::commit_message`] sets it
    /// when there is nothing to ask first.
    pub fn take_commit(&mut self) -> Option<CommitPlan> {
        self.pending_commit.take()
    }

    /// The `▾` menu: commit, then push or sync too, or amend the last
    /// commit.
    pub(crate) fn open_commit_menu(&mut self) {
        let mut items = vec![MenuItem {
            label: "Commit".into(),
            key: "ctrl+enter",
            action: PaneAction::CommitMessage,
        }];
        if !self.remotes.is_empty() {
            items.push(MenuItem {
                label: "Commit & Push".into(),
                key: "",
                action: PaneAction::CommitAndPush,
            });
            items.push(MenuItem {
                label: "Commit & Sync".into(),
                key: "",
                action: PaneAction::CommitAndSync,
            });
        }
        items.extend([MenuItem {
            label: "Amend last commit".into(),
            key: "",
            action: PaneAction::Amend,
        }]);
        let below = self.message.button;
        self.menu = Some(Menu {
            items,
            cursor: 0,
            at: (below.x, below.y.saturating_add(1)),
            upwards: false,
            area: Rect::default(),
            scroll: 0,
        });
    }

    /// Draw the box at `y`: its frame, its text with the cursor while it has
    /// the keyboard, and the button beside it.
    pub(crate) fn render_message(
        &mut self,
        x: u16,
        y: u16,
        width: u16,
        buf: &mut Buffer,
        theme: &ThemeColors,
        focused: bool,
    ) {
        let accent = self.accent;
        let writing = focused && self.writing_message();
        let height = self.message_height();
        let message = &mut self.message;
        let with_button = width >= BUTTON_MIN_WIDTH;
        let box_width = if with_button {
            width - BUTTON.width() as u16 - 1
        } else {
            width
        };
        message.area = Rect::new(x, y, box_width, height);
        let frame = Style::default().fg(if writing { accent } else { theme.border });
        let quiet = Style::default().fg(theme.disabled);
        let inner = box_width.saturating_sub(2);
        let line = "─".repeat(usize::from(inner));
        buf.set_string(x, y, format!("╭{line}╮"), frame);
        buf.set_string(x, y + height - 1, format!("╰{line}╯"), frame);
        let title = " Message · ctrl+enter commits ";
        if inner as usize > title.width() + 2 {
            buf.set_string(x + 2, y, title, quiet);
        }
        let lines = usize::from(height - 2);
        message.text.ensure_cursor_visible(lines);
        let scroll = message.text.scroll_offset();
        let cursor = message.text.cursor();
        let room = inner.saturating_sub(2);
        for row in 0..lines {
            let screen_y = y + 1 + row as u16;
            buf.set_string(x, screen_y, "│", frame);
            buf.set_string(x + box_width - 1, screen_y, "│", frame);
            let index = scroll + row;
            let text = message
                .text
                .lines()
                .get(index)
                .map(String::as_str)
                .unwrap_or("");
            let cursor_here = writing && !message.on_button && index == cursor.row;
            let drawn =
                termide_ui::render_field_text(buf, x + 2, screen_y, room, text, 0, |at, end| {
                    if cursor_here && (at..end).contains(&cursor.col) {
                        Style::default().fg(theme.bg).bg(theme.fg)
                    } else {
                        Style::default().fg(theme.fg)
                    }
                });
            if cursor_here && cursor.col >= text.chars().count() && drawn < room {
                buf.set_string(x + 2 + drawn, screen_y, " ", Style::default().bg(theme.fg));
            }
        }
        if message.text.is_empty() && !writing {
            buf.set_string(x + 2, y + 1, "c to write a message", quiet);
        }
        if with_button {
            let bx = x + box_width + 1;
            let style = if writing && message.on_button {
                Style::default()
                    .fg(theme.bg)
                    .bg(theme.fg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(theme.bg)
                    .bg(accent)
                    .add_modifier(Modifier::BOLD)
            };
            buf.set_string(bx, y + 1, BUTTON, style);
            message.button = Rect::new(bx, y + 1, 9, 1);
            message.arrow = Rect::new(bx + 9, y + 1, 3, 1);
        } else {
            message.button = Rect::default();
            message.arrow = Rect::default();
        }
    }
}
