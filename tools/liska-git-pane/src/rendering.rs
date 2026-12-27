//! Rendering functions for Git Status Panel.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};
use unicode_width::UnicodeWidthStr;

use termide_core::ThemeColors;
use termide_git as git;
use termide_ui::path_utils::truncate_left;
use termide_ui::path_utils::truncate_to_width_str;
use termide_ui::{ScrollBar, ScrollMetrics};
use termide_ui_render::{
    draw_dropdown_row, dropdown_lines, dropdown_row_styles, dropdown_rows_width, dropdown_span,
    follow_scroll, leading_selector_max_width, render_simple_dropdown, InlineSelector,
};

use crate::press::PaneAction;
use crate::types::{GroupKind, Row, Section};
use crate::GitStatusPanel;

/// The fewest cells of text the filtered dropdown keeps beside its label, so a
/// list of short names still leaves room to type.
const FILTER_MIN_FIELD: usize = 12;

/// Draw `filter` as a focused single-line field in the one-row `area`: the
/// cursor and the selection inverse-video, scrolled to keep the cursor in view.
fn render_filter_field(
    buf: &mut Buffer,
    area: Rect,
    filter: &mut termide_ui::TextInput,
    theme: &ThemeColors,
) {
    use unicode_width::UnicodeWidthChar;

    if area.width == 0 {
        return;
    }
    let scroll = filter.follow_scroll(area.width);
    let base = Style::default().fg(theme.fg).bg(theme.bg);
    let invert = Style::default().fg(theme.bg).bg(theme.fg);
    let cursor = filter.cursor_pos();
    let selection = filter.selection_range();
    let end = area.x + area.width;
    let mut x = area.x;
    for (i, c) in filter.text().chars().enumerate().skip(scroll) {
        let w = UnicodeWidthChar::width(c).unwrap_or(1).max(1) as u16;
        if x + w > end {
            break;
        }
        let selected = selection.is_some_and(|(s, e)| i >= s && i < e);
        let style = if i == cursor || selected {
            invert
        } else {
            base
        };
        buf.set_string(x, area.y, c.to_string(), style);
        x += w;
    }
    if cursor >= filter.text().chars().count() && x < end {
        buf[(x, area.y)].set_symbol(" ").set_style(invert);
    }
}

/// Render a selector dropdown with a filter input row on top, shared by the
/// repo and branch selectors.
///
/// The caller supplies the pre-filtered display `items`, the current `filter`
/// text, the highlighted `cursor` position, and `selected_pos` — the index
/// within `items` that is the active selection (if it is in the filtered set).
/// The box is as wide as `content_width` — the widest of all the options, not
/// only those the filter lets through, so it does not jump while typing — and
/// the filter row, within `left..right`, opening at `anchor_x`.
/// Returns the dropdown's screen `Rect` (for click hit-testing) and the applied
/// vertical scroll offset.
#[expect(
    clippy::too_many_arguments,
    reason = "the placement (anchor, width, span, y, height) and the list (rows, filter, cursor, selection, scroll) are each taken from different fields of the repository and branch selectors at its two call sites"
)]
fn render_filtered_dropdown(
    buf: &mut Buffer,
    theme: &ThemeColors,
    anchor_x: u16,
    content_width: usize,
    (left, right): (u16, u16),
    dropdown_y: u16,
    max_dropdown_height: usize,
    rows: &[git::RepoRow],
    filter: &mut termide_ui::TextInput,
    cursor_repo: Option<usize>,
    selected_repo: Option<usize>,
    scroll: usize,
) -> (Rect, usize) {
    // Reserve 1 row for filter input, 1 for separator.
    let filter_rows: u16 = 2;
    let list_max_height = max_dropdown_height.saturating_sub(filter_rows as usize);
    let visible_count = rows.len().min(list_max_height);
    // The cursor is a repository; the rows hold folders between them, so the
    // window follows the row the cursor rests on.
    let cursor_row =
        cursor_repo.and_then(|cursor| rows.iter().position(|row| row.repo == Some(cursor)));
    let scroll_offset = follow_scroll(scroll, cursor_row.unwrap_or(0), visible_count, rows.len());

    let total_height = (visible_count as u16) + filter_rows + 2; // +2 for borders
    let label = format!(" {} ", termide_i18n::t().ui_filter_label());
    let content_width = content_width
        .max(dropdown_rows_width(rows))
        .max(label.width() + FILTER_MIN_FIELD);
    let (dropdown_x, dropdown_width) = dropdown_span(anchor_x, content_width, left, right);
    let area = Rect {
        x: dropdown_x,
        y: dropdown_y,
        width: dropdown_width,
        height: total_height,
    };

    // Draw border and background
    let border_style = Style::default().fg(theme.border_focused);
    let bg_style = Style::default().bg(theme.bg);
    for dy in 0..total_height {
        for dx in 0..dropdown_width {
            let cell = &mut buf[(dropdown_x + dx, dropdown_y + dy)];
            cell.set_style(bg_style);
            if dy == 0 || dy == total_height - 1 {
                if dx == 0 {
                    cell.set_symbol(if dy == 0 { "╭" } else { "╰" });
                } else if dx == dropdown_width - 1 {
                    cell.set_symbol(if dy == 0 { "╮" } else { "╯" });
                } else {
                    cell.set_symbol("─");
                }
                cell.set_style(border_style);
            } else if dx == 0 || dx == dropdown_width - 1 {
                cell.set_symbol("│").set_style(border_style);
            } else {
                cell.set_symbol(" ");
            }
        }
    }

    let inner_width = dropdown_width.saturating_sub(2) as usize;

    // Filter row (row 1 inside border): the label, then the field.
    let label_width = (label.width() as u16).min(inner_width as u16);
    buf.set_stringn(
        dropdown_x + 1,
        dropdown_y + 1,
        &label,
        label_width as usize,
        Style::default().fg(theme.fg),
    );
    render_filter_field(
        buf,
        Rect {
            x: dropdown_x + 1 + label_width,
            y: dropdown_y + 1,
            width: (inner_width as u16).saturating_sub(label_width + 1),
            height: 1,
        },
        filter,
        theme,
    );

    // Separator row (row 2 inside border)
    let sep_y = dropdown_y + 2;
    for dx in 1..dropdown_width - 1 {
        buf[(dropdown_x + dx, sep_y)]
            .set_symbol("─")
            .set_style(Style::default().fg(theme.border));
    }

    // Row list (below separator): repositories and the directories above them.
    let list_y = dropdown_y + filter_rows + 1;
    let lines = dropdown_lines(rows);
    for (i, (row, (prefix, text))) in rows
        .iter()
        .zip(&lines)
        .skip(scroll_offset)
        .take(visible_count)
        .enumerate()
    {
        let (style, line_style) = dropdown_row_styles(
            row,
            Some(scroll_offset + i) == cursor_row,
            selected_repo.is_some() && row.repo == selected_repo,
            theme,
        );
        draw_dropdown_row(
            buf,
            dropdown_x + 1,
            list_y + i as u16,
            inner_width as u16,
            (prefix, text),
            style,
            line_style,
        );
    }

    // Scrollbar
    if visible_count < rows.len() {
        ScrollBar::render(
            buf,
            dropdown_x + dropdown_width - 1,
            list_y,
            visible_count as u16,
            ScrollMetrics::new(scroll_offset, visible_count, rows.len()),
            theme,
            true,
        );
    }

    (area, scroll_offset)
}

impl GitStatusPanel {
    /// Render the main content area
    pub(crate) fn render_content(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        is_focused: bool,
        border_right_x: Option<u16>,
    ) {
        if area.height < 5 {
            return;
        }

        let theme = self.cached_theme;
        let content_area = area;

        // Layout constants
        let selector_height: u16 = 1;
        let separator_height: u16 = 1;
        // The message box under the selectors; the actions are on the host's
        // bar below the separator.
        let message_height = self.message_height();
        let fixed_height = selector_height + message_height + separator_height;
        self.hits.clear();
        let files_area_height = content_area.height.saturating_sub(fixed_height) as usize;

        // Cache viewport height for scroll calculations
        self.viewport_height = files_area_height;

        // A branch checked out nowhere has no files to list, only a note.
        let unchecked = self.viewing_unchecked_branch();
        let total_virtual_lines = if unchecked {
            0
        } else {
            self.total_virtual_lines()
        };

        // Clamp scroll offset
        let max_scroll = total_virtual_lines.saturating_sub(files_area_height);
        if self.scroll_offset > max_scroll {
            self.scroll_offset = max_scroll;
        }

        let mut y = content_area.y;

        // === TOP ZONE: Selectors ===
        self.selector_y = y;

        let t = termide_i18n::t();

        // The path inside the project, not the folder alone: in a project that
        // groups its checkouts by host and team, `crm` names two repositories.
        let repo_name = self
            .repo_manager
            .current()
            .map(|repo| git::relative_name(repo, self.repo_manager.project_root()))
            .unwrap_or_else(|| t.git_no_repo().to_string());
        let branch_name = self
            .shown_branch()
            .map(str::to_string)
            .unwrap_or_else(|| t.git_branch_detached().to_string());
        // The sync or publish button at the row's end, as VS Code has it on
        // its status bar.
        let sync = self.sync_button_label();
        let sync_width = sync
            .as_ref()
            .map_or(0, |(label, _)| label.width() as u16 + 1);
        let selectors_width = content_area.width.saturating_sub(sync_width);
        if let Some((label, action)) = sync.filter(|_| selectors_width >= 20) {
            let bx = content_area.x + content_area.width - (sync_width - 1);
            let style = if action.is_some() {
                Style::default().fg(theme.fg)
            } else {
                Style::default().fg(theme.disabled)
            };
            buf.set_string(bx, y, &label, style);
            if let Some(action) = action {
                self.hits
                    .push((Rect::new(bx, y, sync_width - 1, 1), action));
            }
        }
        let branch_focused = self.current_section == Section::BranchSelector && is_focused;
        let repo_focused = self.current_section == Section::RepoSelector && is_focused;
        let repo_selector =
            InlineSelector::new(&repo_name, self.repo_dropdown_open, repo_focused, &theme)
                .keep_end();
        // The branch is drawn after the repository, but measured first: what a
        // short branch name does not need goes to the repository.
        let branch_width = InlineSelector::new(&branch_name, false, false, &theme).full_width();
        let repo_width = repo_selector.render(
            content_area.x,
            y,
            leading_selector_max_width(selectors_width, branch_width),
            buf,
        );
        let branch_x = content_area.x + repo_width + 2;
        self.branch_selector_x = branch_x;
        let branch_max_width = selectors_width.saturating_sub(repo_width + 2);
        let branch_selector = InlineSelector::new(
            &branch_name,
            self.branch_dropdown_open,
            branch_focused,
            &theme,
        )
        .keep_end();
        branch_selector.render(branch_x, y, branch_max_width, buf);

        y += selector_height;

        // === The commit message ===
        self.render_message(
            content_area.x,
            y,
            content_area.width,
            buf,
            &theme,
            is_focused,
        );
        y += message_height;

        // === MIDDLE ZONE: Files area (unified scroll) ===
        let files_y = y;
        let files_width = content_area.width;

        // Store files area for mouse handling
        self.files_area = Rect {
            x: content_area.x,
            y: files_y,
            width: files_width,
            height: files_area_height as u16,
        };

        let files_active = self.current_section == Section::Files && is_focused;

        if unchecked && files_area_height > 0 {
            let note = t.git_branch_not_checked_out_fmt(
                self.ahead,
                self.behind,
                self.branch.as_deref().unwrap_or("HEAD"),
            );
            buf.set_string(
                content_area.x + 1,
                files_y,
                truncate_to_width_str(&note, files_width.saturating_sub(1) as usize),
                Style::default().fg(theme.disabled),
            );
        }

        // Render visible virtual lines
        for screen_row in 0..files_area_height {
            let vline = self.scroll_offset + screen_row;
            if vline >= total_virtual_lines {
                break;
            }
            let line_y = files_y + screen_row as u16;
            let is_selected = self.cursor == vline && files_active;
            match self.rows[vline] {
                Row::Header(kind) => {
                    self.render_group_header(kind, content_area.x, line_y, files_width, buf, &theme)
                }
                Row::Node(kind, visible_idx) => {
                    self.render_tree_node_line(
                        kind,
                        visible_idx,
                        is_selected,
                        content_area.x,
                        line_y,
                        files_width,
                        buf,
                        &theme,
                        files_active,
                    );
                    if is_selected {
                        self.render_row_buttons(
                            kind,
                            visible_idx,
                            content_area.x,
                            line_y,
                            files_width,
                            buf,
                            &theme,
                        );
                    }
                }
            }
        }

        // Single scrollbar for entire files area
        self.scrollbars.vertical = None;
        if let Some(border_x) = border_right_x {
            self.scrollbars.vertical = ScrollBar::render_tracked(
                buf,
                border_x,
                files_y,
                files_area_height as u16,
                ScrollMetrics::new(self.scroll_offset, files_area_height, total_virtual_lines),
                &theme,
                files_active,
            );
        }

        // === STICKY HEADER ===
        // The header of the list at the top, when it has scrolled out of view,
        // so the user always knows which list they see.
        if total_virtual_lines > 0 {
            let top = self.scroll_offset.min(total_virtual_lines - 1);
            let sticky = self.rows[..=top]
                .iter()
                .rposition(|row| matches!(row, Row::Header(_)));
            if let Some(at) = sticky.filter(|&at| at < self.scroll_offset) {
                if let Row::Header(kind) = self.rows[at] {
                    self.render_group_header(
                        kind,
                        content_area.x,
                        files_y,
                        files_width,
                        buf,
                        &theme,
                    );
                }
            }
        }

        y += files_area_height as u16;

        // The separator above the host's bar.
        self.render_horizontal_line(content_area.x, y, content_area.width, buf, &theme);

        // No buttons below: the host's bar has the actions.
        self.buttons_y = u16::MAX;
        self.cached_buttons_height = 0;

        // === DROPDOWNS (rendered last to overlay) ===
        // A dropdown may take the whole width of the panel, whichever selector
        // it opens under.
        let span = (content_area.x, content_area.x + content_area.width);
        if self.repo_dropdown_open {
            let dropdown_y = content_area.y + 1;
            let max_dropdown_height = content_area.height.saturating_sub(3) as usize;
            let selected_idx = self.repo_manager.selected_index();

            if self.show_repo_filter {
                // Filtered dropdown: filter row, then the tree of what matches —
                // best match first, each under the directories it lives in.
                let filtered_indices = self.filtered_repo_indices();
                let rows = self.filtered_repo_rows();
                let all_width = dropdown_rows_width(&self.repo_rows());
                let cursor_repo = filtered_indices.get(self.dropdown_cursor).copied();
                let selected_repo = filtered_indices
                    .contains(&selected_idx)
                    .then_some(selected_idx);
                let (area, scroll_offset) = render_filtered_dropdown(
                    buf,
                    &theme,
                    content_area.x,
                    all_width,
                    span,
                    dropdown_y,
                    max_dropdown_height,
                    &rows,
                    &mut self.repo_filter,
                    cursor_repo,
                    selected_repo,
                    self.dropdown_scroll,
                );
                self.dropdown_scroll = scroll_offset;
                self.repo_dropdown_area = Some(area);
            } else {
                // The project's repositories as the tree they live in; the
                // cursor is a row of it, folders included.
                let rows = self.repo_rows();
                let visible_count = rows.len().min(max_dropdown_height);
                let (dropdown_x, dropdown_width) =
                    dropdown_span(content_area.x, dropdown_rows_width(&rows), span.0, span.1);
                self.repo_dropdown_area = Some(Rect {
                    x: dropdown_x,
                    y: dropdown_y,
                    width: dropdown_width,
                    height: visible_count as u16 + 2,
                });
                self.dropdown_scroll = render_simple_dropdown(
                    &rows,
                    selected_idx,
                    self.dropdown_cursor,
                    self.dropdown_scroll,
                    Rect::new(
                        dropdown_x,
                        dropdown_y,
                        dropdown_width,
                        max_dropdown_height as u16,
                    ),
                    buf,
                    &theme,
                );
            }
        } else {
            self.repo_dropdown_area = None;
        }
        if self.branch_dropdown_open {
            let dropdown_y = content_area.y + 1;
            let max_dropdown_height = content_area.height.saturating_sub(3) as usize;

            let current_branch_idx = self.shown_branch_index();
            if self.show_branch_filter {
                // Filtered dropdown: render filter row + filtered branch list
                let filtered_indices = self.filtered_branch_indices();
                let filtered_branches: Vec<String> = self
                    .branch_choices()
                    .iter()
                    .map(|choice| match choice {
                        crate::filter::BranchChoice::Branch(i) => self.branch_label(*i),
                        crate::filter::BranchChoice::Create(name) => {
                            format!("+ Create branch {name}")
                        }
                    })
                    .collect();
                let selected_pos = filtered_indices
                    .iter()
                    .position(|&i| i == current_branch_idx);
                let all_labels: Vec<String> = (0..self.branches.len())
                    .map(|i| self.branch_label(i))
                    .collect();
                let all_width = dropdown_rows_width(&git::flat_rows(&all_labels));
                let (area, scroll_offset) = render_filtered_dropdown(
                    buf,
                    &theme,
                    branch_x,
                    all_width,
                    span,
                    dropdown_y,
                    max_dropdown_height,
                    &git::flat_rows(&filtered_branches),
                    &mut self.branch_filter,
                    Some(self.dropdown_cursor),
                    selected_pos,
                    self.dropdown_scroll,
                );
                self.dropdown_scroll = scroll_offset;
                self.branch_dropdown_area = Some(area);
            } else {
                // Normal dropdown (no filter)
                let labels: Vec<String> = (0..self.branches.len())
                    .map(|i| self.branch_label(i))
                    .collect();
                let visible_count = labels.len().min(max_dropdown_height);
                let rows = git::flat_rows(&labels);
                let (dropdown_x, dropdown_width) =
                    dropdown_span(branch_x, dropdown_rows_width(&rows), span.0, span.1);
                self.branch_dropdown_area = Some(Rect {
                    x: dropdown_x,
                    y: dropdown_y,
                    width: dropdown_width,
                    height: visible_count as u16 + 2,
                });
                self.dropdown_scroll = render_simple_dropdown(
                    &rows,
                    current_branch_idx,
                    self.dropdown_cursor,
                    self.dropdown_scroll,
                    Rect::new(
                        dropdown_x,
                        dropdown_y,
                        dropdown_width,
                        max_dropdown_height as u16,
                    ),
                    buf,
                    &theme,
                );
            }
        } else {
            self.branch_dropdown_area = None;
        }

        // An open menu goes over everything.
        self.render_menu(content_area, buf, &theme);
    }

    /// A list's header: its name and how many files it holds.
    fn render_group_header(
        &mut self,
        kind: GroupKind,
        x: u16,
        y: u16,
        width: u16,
        buf: &mut Buffer,
        theme: &ThemeColors,
    ) {
        let count = self.group(kind).files.len();
        let title = format!("{} ({})", kind.title(), count);
        Self::render_section_header(&title, false, x, y, width, buf, theme);
        if count == 0 {
            return;
        }
        // The list's own buttons at its end, as VS Code's: stage, discard or
        // unstage all of it.
        let abort = match self.stopped {
            Some(crate::remote::Stopped::Rebase) => "Abort rebase",
            _ => "Abort merge",
        };
        let merge = [
            (abort, PaneAction::AbortMerge),
            ("+", PaneAction::StageGroup(GroupKind::Merge)),
        ];
        let buttons: &[(&str, PaneAction)] = match kind {
            GroupKind::Merge if self.stopped.is_some() => &merge,
            GroupKind::Merge => &[("+", PaneAction::StageGroup(GroupKind::Merge))],
            GroupKind::Staged => &[("−", PaneAction::UnstageGroup)],
            GroupKind::Changes => &[
                ("+", PaneAction::StageGroup(GroupKind::Changes)),
                ("×", PaneAction::DiscardGroup(GroupKind::Changes)),
            ],
            GroupKind::Untracked => &[
                ("+", PaneAction::StageGroup(GroupKind::Untracked)),
                ("×", PaneAction::DiscardGroup(GroupKind::Untracked)),
            ],
        };
        let text_width = buttons
            .iter()
            .map(|(label, _)| label.width() as u16 + 3)
            .sum::<u16>()
            - 1;
        let title_width = title.width() as u16 + 3;
        if width < title_width + text_width + 6 {
            return;
        }
        let start = x + width - 2 - text_width;
        buf.set_string(start - 1, y, " ", Style::default());
        let style = Style::default().fg(theme.fg);
        let mut bx = start;
        for (i, (label, action)) in buttons.iter().enumerate() {
            let w = label.width() as u16 + 2;
            buf.set_string(bx, y, format!("[{label}]"), style);
            if i + 1 < buttons.len() {
                buf.set_string(bx + w, y, " ", Style::default());
            }
            self.hits.push((Rect::new(bx, y, w, 1), *action));
            bx += w + 1;
        }
        buf.set_string(start + text_width, y, " ", Style::default());
    }

    /// The cursor's row's own buttons, before its letter, while no files
    /// are marked: stage or unstage, discard, edit.
    #[expect(
        clippy::too_many_arguments,
        reason = "&self, one row's (x, y, width) as the other row renderers here take it, which list and row"
    )]
    fn render_row_buttons(
        &mut self,
        kind: GroupKind,
        visible_idx: usize,
        x: u16,
        y: u16,
        width: u16,
        buf: &mut Buffer,
        theme: &ThemeColors,
    ) {
        if !self.marked.is_empty() {
            return;
        }
        let tree = &self.group(kind).tree;
        let Some(&tree_idx) = tree.visible.get(visible_idx) else {
            return;
        };
        let node = &tree.tree[tree_idx];
        let is_file = matches!(node.kind, crate::tree::TreeNodeKind::File { .. });
        let name_end = 2
            + tree
                .prefixes
                .get(visible_idx)
                .map(|p| p.width())
                .unwrap_or(0) as u16
            + node.label.width() as u16
            + if is_file { 0 } else { 3 };
        let mut buttons: Vec<(&str, PaneAction)> = match kind {
            GroupKind::Staged => vec![("−", PaneAction::Unstage)],
            GroupKind::Merge => vec![("+", PaneAction::Stage)],
            GroupKind::Changes | GroupKind::Untracked => {
                vec![("+", PaneAction::Stage), ("×", PaneAction::Discard)]
            }
        };
        if is_file {
            buttons.push(("¶", PaneAction::OpenFiles));
        }
        let text_width = buttons.len() as u16 * 4 - 1;
        // The letter is at width - 2; a space before it.
        if width < name_end + text_width + 6 {
            return;
        }
        let start = x + width - 4 - text_width;
        let style = theme.cursor_row();
        for (i, (symbol, action)) in buttons.iter().enumerate() {
            let bx = start + i as u16 * 4;
            buf.set_string(bx, y, format!("[{symbol}]"), style);
            self.hits.push((Rect::new(bx, y, 3, 1), *action));
        }
    }

    /// Render a section header as a horizontal line with embedded title.
    fn render_section_header(
        title: &str,
        _is_selected: bool,
        x: u16,
        y: u16,
        width: u16,
        buf: &mut Buffer,
        theme: &ThemeColors,
    ) {
        let header_style = Style::default().fg(theme.disabled);

        let title_with_space = format!(" {} ", title);
        let title_width = title_with_space.width();

        buf.set_string(x, y, "─", header_style);
        buf.set_string(x + 1, y, &title_with_space, header_style);

        let after_title = x + 1 + title_width as u16;
        let remaining = width.saturating_sub(1 + title_width as u16);
        for dx in 0..remaining {
            buf.set_string(after_title + dx, y, "─", header_style);
        }
    }

    /// Get color and modifier for file status
    pub(crate) fn get_file_style(
        status: char,
        untracked: bool,
        theme: &ThemeColors,
    ) -> (Color, Modifier) {
        if untracked {
            (theme.success, Modifier::empty())
        } else {
            match status {
                'M' => (theme.warning, Modifier::empty()),
                'D' => (theme.error, Modifier::CROSSED_OUT),
                'A' | 'R' => (theme.success, Modifier::empty()),
                _ => (theme.fg, Modifier::empty()),
            }
        }
    }

    /// The letter shown at the end of a file's row: git's own, `U` for a
    /// new file, `!` for a conflict.
    pub(crate) fn status_letter(kind: GroupKind, status: char, untracked: bool) -> char {
        if kind == GroupKind::Merge {
            '!'
        } else if untracked {
            'U'
        } else {
            status
        }
    }

    /// Render a tree node line (directory or file): the mark of a selected
    /// file, the tree, the name, a folded folder's count, the letter.
    #[expect(
        clippy::too_many_arguments,
        reason = "&self, one row's (x, y, width) as the other row renderers here take it, which list and row, and the selection and focus"
    )]
    pub(crate) fn render_tree_node_line(
        &self,
        kind: GroupKind,
        visible_idx: usize,
        is_selected: bool,
        x: u16,
        y: u16,
        width: u16,
        buf: &mut Buffer,
        theme: &ThemeColors,
        is_focused: bool,
    ) {
        let ft = &self.group(kind).tree;
        let Some(&tree_idx) = ft.visible.get(visible_idx) else {
            return;
        };
        let node = &ft.tree[tree_idx];
        let prefix = ft
            .prefixes
            .get(visible_idx)
            .map(|s| s.as_str())
            .unwrap_or("");
        let marked = self.is_marked_node(kind, tree_idx);

        // Name, what follows it dimly, colour, and the letter at the end.
        let (fg_color, extra_modifier, label, note, letter) = match node.kind {
            crate::tree::TreeNodeKind::Directory { expanded } => {
                let (status, untracked) = ft
                    .node_status
                    .get(tree_idx)
                    .copied()
                    .unwrap_or(('?', false));
                let (color, _modifier) = Self::get_file_style(status, untracked, theme);
                const DIR_COLLAPSED: &str = if cfg!(windows) { "►" } else { "▶" };
                let arrow = if expanded { "▼" } else { DIR_COLLAPSED };
                let (note, letter) = if expanded {
                    (String::new(), None)
                } else {
                    let count = ft.file_counts.get(tree_idx).copied().unwrap_or(0);
                    let files = if count == 1 { "file" } else { "files" };
                    (
                        format!(" · {count} {files}"),
                        Some(Self::status_letter(kind, status, untracked)),
                    )
                };
                (
                    color,
                    Modifier::empty(),
                    format!("{} /{}", arrow, node.label),
                    note,
                    letter,
                )
            }
            crate::tree::TreeNodeKind::File {
                status, untracked, ..
            } => {
                let (color, modifier) = Self::get_file_style(status, untracked, theme);
                // A flat list names the folder after the file.
                let note = if self.flat {
                    node.full_path
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(|p| format!("  {}/", p.to_string_lossy().replace('\\', "/")))
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let letter = Self::status_letter(kind, status, untracked);
                (color, modifier, node.label.clone(), note, Some(letter))
            }
        };

        let on_cursor = is_selected && is_focused;
        let label_style = if on_cursor {
            theme.cursor_row()
        } else if marked {
            Style::default()
                .fg(self.accent)
                .add_modifier(Modifier::BOLD | extra_modifier)
        } else {
            Style::default().fg(fg_color).add_modifier(extra_modifier)
        };
        let plain = if on_cursor {
            theme.cursor_row()
        } else {
            Style::default().fg(fg_color)
        };
        let dim = if on_cursor {
            theme.cursor_row()
        } else {
            Style::default().fg(theme.disabled)
        };

        if on_cursor {
            for dx in 0..width {
                buf[(x + dx, y)].set_symbol(" ").set_style(label_style);
            }
        }

        // The tree, with the mark of a selected file in its first column.
        let prefix_part = format!("  {}", prefix);
        let prefix_len = prefix_part.width() as u16;
        buf.set_string(x, y, &prefix_part, plain);
        if marked {
            let mark_style = if on_cursor {
                theme.cursor_row()
            } else {
                Style::default()
                    .fg(self.accent)
                    .add_modifier(Modifier::BOLD)
            };
            buf.set_string(x, y, "+", mark_style);
        }

        // The letter at the end, one column from the edge.
        let letter_room: u16 = if letter.is_some() { 3 } else { 1 };
        if let Some(letter) = letter.filter(|_| width > prefix_len + letter_room + 2) {
            let style = if on_cursor {
                theme.cursor_row()
            } else {
                Style::default().fg(fg_color).add_modifier(Modifier::BOLD)
            };
            buf.set_string(x + width - 2, y, letter.to_string(), style);
        }

        // The name, and what follows it as far as there is room.
        let room = width.saturating_sub(prefix_len + letter_room) as usize;
        if room > 0 {
            let shown = truncate_left(&label, room);
            let used = shown.width();
            buf.set_string(x + prefix_len, y, &shown, label_style);
            if !note.is_empty() && used + 2 < room {
                let note = truncate_to_width_str(&note, room - used);
                buf.set_string(x + prefix_len + used as u16, y, note, dim);
            }
        }
    }

    /// Render a horizontal line separator
    pub(crate) fn render_horizontal_line(
        &self,
        x: u16,
        y: u16,
        width: u16,
        buf: &mut Buffer,
        theme: &ThemeColors,
    ) {
        let style = Style::default().fg(theme.border);
        for i in 0..width {
            buf[(x + i, y)].set_symbol("─").set_style(style);
        }
    }

    /// Check if coordinates are within a rect
    pub(crate) fn is_in_rect(&self, col: u16, row: u16, rect: Rect) -> bool {
        col >= rect.x && col < rect.x + rect.width && row >= rect.y && row < rect.y + rect.height
    }
}
