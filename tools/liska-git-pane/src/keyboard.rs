//! Keyboard handling for the Git Status panel: dropdown-filter typing
//! interception, configurable hotkeys, and cursor/section navigation.

use crossterm::event::KeyCode;

use termide_config::{is_go_end, is_go_home, is_move_down, is_move_up};
use termide_core::{KeyChord, PanelEvent};

use crate::types::{Section, Selection};
use crate::GitStatusPanel;

impl GitStatusPanel {
    /// Handle a key chord. Trait `Panel::handle_key` delegates here.
    pub(crate) fn on_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        let key = chord.raw;

        // An open menu takes the keys first, then the message box.
        if let Some(events) = self.menu_key(key) {
            return events;
        }
        if self.writing_message() {
            return self.message_key(key);
        }

        // An open repo or branch dropdown has a filter field: typing narrows
        // the list instead of triggering hotkeys, and the field edits like any
        // other.
        if self.handle_filter_key(key) {
            return vec![];
        }

        // `c` commits what is staged, `m` opens `… More`.
        if key.modifiers.is_empty() {
            match key.code {
                KeyCode::Char('c') => {
                    self.start_writing();
                    return vec![];
                }
                KeyCode::Char('m') => return self.press(crate::PaneAction::More),
                KeyCode::Char('o') if self.shows_unchecked_branch() => {
                    return self.press(crate::PaneAction::Checkout)
                }
                // `p`, then one more key: none acts on the remote alone.
                KeyCode::Char('p') => return self.press(crate::PaneAction::Remote),
                KeyCode::Char('f') => return self.press(crate::PaneAction::Fetch),
                KeyCode::Char('b') => return self.press(crate::PaneAction::Branches),
                _ => {}
            }
        }

        // Selecting several files, and what acts on them.
        if self.current_section == Section::Files {
            use crossterm::event::KeyModifiers;
            let plain = key.modifiers.is_empty();
            let shift = key.modifiers == KeyModifiers::SHIFT;
            match key.code {
                KeyCode::Char(' ') if plain => {
                    self.toggle_mark_at_cursor();
                    return vec![];
                }
                KeyCode::Insert => {
                    self.toggle_mark_at_cursor();
                    return vec![];
                }
                KeyCode::Up | KeyCode::Down if shift => {
                    self.mark_cursor();
                    if key.code == KeyCode::Up {
                        self.handle_up_key();
                    } else {
                        self.handle_down_key();
                    }
                    if self.current_section == Section::Files {
                        self.mark_cursor();
                    }
                    return vec![];
                }
                KeyCode::Char('a') if key.modifiers == KeyModifiers::CONTROL => {
                    self.mark_all();
                    return vec![];
                }
                KeyCode::Esc if self.has_marks() => {
                    self.clear_marks();
                    return vec![];
                }
                KeyCode::Char('i') if plain => {
                    self.ignore_targets();
                    return vec![];
                }
                // `d` discards, as backspace does: a letter like the others.
                KeyCode::Char('d') if plain => return self.initiate_revert(),
                _ => {}
            }
        }

        // Configurable actions via HotkeyTable
        if self.hotkeys.matches("stage", &key) {
            if self.current_section == Section::Files {
                self.stage_targets();
            }
            return vec![];
        }

        if self.hotkeys.matches("unstage", &key) {
            if self.current_section == Section::Files {
                self.unstage_targets();
            }
            return vec![];
        }

        if self.hotkeys.matches("view", &key) {
            if self.current_section == Section::Files
                && matches!(self.get_selection(), Some(Selection::File(..)))
            {
                return self.open_file(false);
            }
            return vec![];
        }
        if self.hotkeys.matches("edit", &key) {
            if self.current_section == Section::Files
                && matches!(self.get_selection(), Some(Selection::File(..)))
            {
                return self.open_file(true);
            }
            return vec![];
        }
        if self.hotkeys.matches("info", &key) {
            if self.current_section == Section::Files
                && matches!(self.get_selection(), Some(Selection::File(..)))
            {
                return self.show_file_properties();
            }
            return vec![];
        }
        if self.hotkeys.matches("revert", &key) {
            if self.current_section == Section::Files {
                return self.initiate_revert();
            }
            return vec![];
        }
        // `t`: a flat list of files, or the tree again.
        if key.code == KeyCode::Char('t') && key.modifiers.is_empty() {
            self.toggle_flat();
            return vec![];
        }
        if self.hotkeys.matches("toggle_folds", &key) {
            self.toggle_all_folds();
            return vec![];
        }
        if self.hotkeys.matches("refresh", &key) {
            self.refresh();
            self.status_message = Some((termide_i18n::t().git_refreshed().to_string(), false));
            if let Some(repo) = self.repo_manager.current() {
                use termide_core::event::{GitOperationType, PanelEvent};
                return vec![PanelEvent::GitOperation {
                    operation: GitOperationType::Fetch,
                    repo_path: repo.to_path_buf(),
                }];
            }
            return vec![];
        }

        // Vim-aware navigation (j/k/g/G when vim_mode is enabled)
        if is_move_up(&key, self.vim_mode) {
            self.handle_up_key();
            return vec![];
        }
        if is_move_down(&key, self.vim_mode) {
            self.handle_down_key();
            return vec![];
        }
        if is_go_home(&key, self.vim_mode) && self.current_section == Section::Files {
            self.cursor = self.first_selectable_line();
            self.ensure_cursor_visible();
            return vec![];
        }
        if is_go_end(&key, self.vim_mode) && self.current_section == Section::Files {
            self.cursor = self.last_selectable_line();
            self.ensure_cursor_visible();
            return vec![];
        }

        match key.code {
            KeyCode::Tab => {
                self.next_section();
            }
            KeyCode::BackTab => {
                self.prev_section();
            }
            KeyCode::PageUp => {
                if self.current_section == Section::Files {
                    let page_size = self.viewport_height.max(1);
                    let mut new_cursor = self.cursor.saturating_sub(page_size);
                    while new_cursor > 0 && !self.is_selectable_line(new_cursor) {
                        new_cursor -= 1;
                    }
                    if self.is_selectable_line(new_cursor) {
                        self.cursor = new_cursor;
                    }
                    self.ensure_cursor_visible();
                }
            }
            KeyCode::PageDown => {
                if self.current_section == Section::Files {
                    let max = self.total_virtual_lines();
                    let page_size = self.viewport_height.max(1);
                    let target = (self.cursor + page_size).min(max.saturating_sub(1));
                    let mut new_cursor = target;
                    while new_cursor > self.cursor && !self.is_selectable_line(new_cursor) {
                        new_cursor -= 1;
                    }
                    if new_cursor > self.cursor && self.is_selectable_line(new_cursor) {
                        self.cursor = new_cursor;
                    }
                    self.ensure_cursor_visible();
                    if self.cursor == self.last_selectable_line() && max > self.viewport_height {
                        self.scroll_offset = max.saturating_sub(self.viewport_height);
                    }
                }
            }
            KeyCode::Home => {
                if self.current_section == Section::Files {
                    // The first row of the cursor's list.
                    if let Some((first, _)) = self.cursor_group_span() {
                        self.cursor = first;
                    }
                    self.ensure_cursor_visible();
                }
            }
            KeyCode::End => {
                if self.current_section == Section::Files {
                    // The last row of the cursor's list.
                    if let Some((_, last)) = self.cursor_group_span() {
                        self.cursor = last;
                    }
                    self.ensure_cursor_visible();
                }
            }
            KeyCode::Left if self.repo_dropdown_open && !self.show_repo_filter => {
                self.set_repo_dir_open(self.dropdown_cursor, Some(false));
            }
            KeyCode::Right if self.repo_dropdown_open && !self.show_repo_filter => {
                self.set_repo_dir_open(self.dropdown_cursor, Some(true));
            }
            KeyCode::Left => match self.current_section {
                Section::BranchSelector => {
                    self.current_section = Section::RepoSelector;
                }
                Section::Buttons => {
                    if self.selected_button > 0 {
                        self.selected_button -= 1;
                    }
                }
                Section::Files => self.set_cursor_folder_open(false),
                _ => {}
            },
            KeyCode::Right => match self.current_section {
                Section::RepoSelector => {
                    self.current_section = Section::BranchSelector;
                }
                Section::Buttons => {
                    let max = self.get_visible_buttons().len().saturating_sub(1);
                    if self.selected_button < max {
                        self.selected_button += 1;
                    }
                }
                Section::Files => self.set_cursor_folder_open(true),
                _ => {}
            },
            KeyCode::Enter => {
                return self.handle_enter_key();
            }
            KeyCode::Esc => {
                if self.branch_dropdown_open {
                    self.branch_dropdown_open = false;
                    self.reset_branch_filter();
                } else if self.repo_dropdown_open {
                    self.repo_dropdown_open = false;
                    self.reset_repo_filter();
                }
            }
            _ => {}
        }

        vec![]
    }
}
