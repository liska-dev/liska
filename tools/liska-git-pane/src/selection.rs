//! Selection, section navigation, cursor movement, and click hit-testing.

use std::path::PathBuf;

use unicode_width::UnicodeWidthStr;

use termide_core::PanelEvent;

use crate::tree;
use crate::types::{GroupKind, Row, Section, Selection};
use crate::GitStatusPanel;

impl GitStatusPanel {
    /// Move to next section
    pub(crate) fn next_section(&mut self) {
        self.current_section = match self.current_section {
            Section::RepoSelector => Section::BranchSelector,
            Section::BranchSelector => {
                if self.has_any_files() {
                    Section::Files
                } else {
                    Section::Buttons
                }
            }
            Section::Files => Section::Buttons,
            Section::Buttons => Section::RepoSelector,
        };
    }

    /// Move to previous section
    pub(crate) fn prev_section(&mut self) {
        self.current_section = match self.current_section {
            Section::RepoSelector => Section::Buttons,
            Section::BranchSelector => Section::RepoSelector,
            Section::Files => Section::BranchSelector,
            Section::Buttons => {
                if self.has_any_files() {
                    Section::Files
                } else {
                    Section::BranchSelector
                }
            }
        };
    }

    /// The list `kind`.
    pub(crate) fn group(&self, kind: GroupKind) -> &crate::types::Group {
        &self.groups[kind.index()]
    }

    /// What the row `vline` shows.
    pub(crate) fn selection_at(&self, vline: usize) -> Option<Selection> {
        match *self.rows.get(vline)? {
            Row::Header(kind) => Some(Selection::Header(kind)),
            Row::Node(kind, visible) => {
                let tree = &self.group(kind).tree;
                let tree_idx = *tree.visible.get(visible)?;
                Some(match tree.tree[tree_idx].kind {
                    tree::TreeNodeKind::Directory { .. } => Selection::Dir(kind, tree_idx),
                    tree::TreeNodeKind::File { file_index, .. } => {
                        Selection::File(kind, file_index)
                    }
                })
            }
        }
    }

    /// Get current selection based on cursor position (virtual line)
    pub(crate) fn get_selection(&self) -> Option<Selection> {
        self.selection_at(self.cursor)
    }

    /// Whether the cursor can stand on row `vline`: a file, a folder, or the
    /// header of a list that holds something.
    pub(crate) fn is_selectable_line(&self, vline: usize) -> bool {
        match self.rows.get(vline) {
            Some(Row::Header(kind)) => !self.group(*kind).files.is_empty(),
            Some(Row::Node(..)) => true,
            None => false,
        }
    }

    /// Check if there are any files in any list.
    pub(crate) fn has_any_files(&self) -> bool {
        self.groups.iter().any(|group| !group.files.is_empty())
    }

    /// Get first selectable virtual line
    pub(crate) fn first_selectable_line(&self) -> usize {
        (0..self.rows.len())
            .find(|&vline| self.is_selectable_line(vline))
            .unwrap_or(0)
    }

    /// Get last selectable virtual line
    pub(crate) fn last_selectable_line(&self) -> usize {
        (0..self.rows.len())
            .rev()
            .find(|&vline| self.is_selectable_line(vline))
            .unwrap_or(0)
    }

    /// Find the nearest selectable line to the given position
    /// Prefers moving backward (up) when current line is not selectable
    pub(crate) fn find_nearest_selectable_line(&self, vline: usize) -> usize {
        (0..vline)
            .rev()
            .find(|&target| self.is_selectable_line(target))
            .or_else(|| ((vline + 1)..self.rows.len()).find(|&t| self.is_selectable_line(t)))
            .unwrap_or_else(|| self.first_selectable_line())
    }

    /// Ensure cursor is visible in viewport
    pub(crate) fn ensure_cursor_visible(&mut self) {
        self.scroll_offset = termide_ui::ensure_offset_visible(
            self.scroll_offset,
            self.cursor,
            self.viewport_height,
        );
    }

    /// Get total virtual lines count (headers + items)
    pub(crate) fn total_virtual_lines(&self) -> usize {
        self.rows.len()
    }

    /// Item count of the currently open selector dropdown (repo or branch).
    pub(crate) fn open_dropdown_len(&self) -> usize {
        if self.repo_dropdown_open {
            if self.show_repo_filter {
                self.filtered_repo_indices().len()
            } else {
                self.repo_rows().len()
            }
        } else if self.branch_dropdown_open {
            if self.show_branch_filter {
                self.filtered_branch_indices().len()
            } else {
                self.branches.len()
            }
        } else {
            0
        }
    }

    /// The files of the row under the cursor, with their list: the file, or
    /// every file under a folder, or every file of a list for its header.
    pub(crate) fn cursor_files(&self) -> Vec<(GroupKind, PathBuf)> {
        let Some(selection) = self.get_selection() else {
            return Vec::new();
        };
        let kind = selection.group();
        let group = self.group(kind);
        let paths: Vec<PathBuf> = match selection {
            Selection::Header(_) => group.files.iter().map(|f| f.path.clone()).collect(),
            Selection::Dir(_, idx) => tree::collect_files_under(&group.tree.tree, idx),
            Selection::File(_, idx) => group
                .files
                .get(idx)
                .map(|f| f.path.clone())
                .into_iter()
                .collect(),
        };
        paths.into_iter().map(|path| (kind, path)).collect()
    }

    /// The files of the row under the cursor in the lists of `staged` (the
    /// staged list) or not (the others).
    pub(crate) fn get_selected_files(&self, staged: bool) -> Vec<PathBuf> {
        self.cursor_files()
            .into_iter()
            .filter(|(kind, _)| (*kind == GroupKind::Staged) == staged)
            .map(|(_, path)| path)
            .collect()
    }

    /// The first and last row of the list the cursor is in, header included.
    pub(crate) fn cursor_group_span(&self) -> Option<(usize, usize)> {
        let kind = self.get_selection()?.group();
        let header = self.rows.iter().position(|row| *row == Row::Header(kind))?;
        let rows = self.group(kind).tree.visible.len();
        let first = if rows > 0 { header + 1 } else { header };
        Some((first, header + rows))
    }

    /// Open or fold the folder under the cursor; nothing on other rows.
    pub(crate) fn set_cursor_folder_open(&mut self, open: bool) {
        if let Some(Selection::Dir(kind, idx)) = self.get_selection() {
            let expanded = matches!(
                self.group(kind).tree.tree[idx].kind,
                tree::TreeNodeKind::Directory { expanded: true }
            );
            if expanded != open {
                self.toggle_dir_expand(kind, idx);
            }
        }
    }

    /// Whether the node `tree_idx` of list `kind` is marked: a file that is,
    /// or a folder all of whose files are.
    pub(crate) fn is_marked_node(&self, kind: GroupKind, tree_idx: usize) -> bool {
        if self.marked.is_empty() {
            return false;
        }
        let tree = &self.group(kind).tree.tree;
        match tree[tree_idx].kind {
            tree::TreeNodeKind::File { .. } => self
                .marked
                .contains(&(kind, tree[tree_idx].full_path.clone())),
            tree::TreeNodeKind::Directory { .. } => {
                let files = tree::collect_files_under(tree, tree_idx);
                !files.is_empty()
                    && files
                        .into_iter()
                        .all(|path| self.marked.contains(&(kind, path)))
            }
        }
    }

    /// The repository-relative path of the selected file or directory row,
    /// as the global copy key puts it on the clipboard.
    pub(crate) fn selected_path(&self) -> Option<PathBuf> {
        match self.get_selection()? {
            Selection::File(kind, idx) => self.group(kind).files.get(idx).map(|f| f.path.clone()),
            Selection::Dir(kind, idx) => self
                .group(kind)
                .tree
                .tree
                .get(idx)
                .map(|n| n.full_path.clone()),
            Selection::Header(_) => None,
        }
    }

    // =========================================================================
    // Keyboard Navigation Helpers
    // =========================================================================

    /// Handle Up key navigation
    pub(crate) fn handle_up_key(&mut self) {
        match self.current_section {
            Section::RepoSelector => {
                if self.repo_dropdown_open && self.dropdown_cursor > 0 {
                    self.dropdown_cursor -= 1;
                }
            }
            Section::BranchSelector => {
                if self.branch_dropdown_open && self.dropdown_cursor > 0 {
                    self.dropdown_cursor -= 1;
                }
            }
            Section::Files => {
                let first = self.first_selectable_line();
                if self.cursor == first {
                    self.current_section = Section::BranchSelector;
                } else {
                    let mut new_cursor = self.cursor;
                    while new_cursor > 0 {
                        new_cursor -= 1;
                        if self.is_selectable_line(new_cursor) {
                            self.cursor = new_cursor;
                            self.ensure_cursor_visible();
                            break;
                        }
                    }
                }
            }
            Section::Buttons => {
                if self.has_any_files() {
                    self.current_section = Section::Files;
                    self.cursor = self.last_selectable_line();
                    self.ensure_cursor_visible();
                } else {
                    self.current_section = Section::BranchSelector;
                }
            }
        }
    }

    /// Handle Down key navigation
    pub(crate) fn handle_down_key(&mut self) {
        match self.current_section {
            Section::RepoSelector => {
                if self.repo_dropdown_open {
                    let len = self.open_dropdown_len();
                    if self.dropdown_cursor + 1 < len {
                        self.dropdown_cursor += 1;
                    }
                } else if self.has_any_files() {
                    self.current_section = Section::Files;
                    self.cursor = self.first_selectable_line();
                    self.ensure_cursor_visible();
                } else {
                    self.current_section = Section::Buttons;
                }
            }
            Section::BranchSelector => {
                if self.branch_dropdown_open {
                    let len = if self.show_branch_filter {
                        self.filtered_branch_indices().len()
                    } else {
                        self.branches.len()
                    };
                    if self.dropdown_cursor + 1 < len {
                        self.dropdown_cursor += 1;
                    }
                } else if self.has_any_files() {
                    self.current_section = Section::Files;
                    self.cursor = self.first_selectable_line();
                    self.ensure_cursor_visible();
                } else {
                    self.current_section = Section::Buttons;
                }
            }
            Section::Files => {
                let last = self.last_selectable_line();
                if self.cursor == last {
                    self.current_section = Section::Buttons;
                    let total = self.total_virtual_lines();
                    if total > self.viewport_height {
                        self.scroll_offset = total - self.viewport_height;
                    }
                } else {
                    let max = self.total_virtual_lines();
                    let mut new_cursor = self.cursor;
                    while new_cursor + 1 < max {
                        new_cursor += 1;
                        if self.is_selectable_line(new_cursor) {
                            self.cursor = new_cursor;
                            self.ensure_cursor_visible();
                            break;
                        }
                    }
                }
            }
            Section::Buttons => {
                // At bottom, do nothing
            }
        }
    }

    /// Handle Enter key
    pub(crate) fn handle_enter_key(&mut self) -> Vec<PanelEvent> {
        match self.current_section {
            Section::Files => {
                match self.get_selection() {
                    // A file opens its diff; staging has its own keys.
                    Some(Selection::File(..)) => return self.open_file(false),
                    Some(Selection::Dir(kind, idx)) => self.toggle_dir_expand(kind, idx),
                    _ => {}
                }
                vec![]
            }
            Section::RepoSelector => {
                if self.repo_dropdown_open {
                    // When filtering, resolve the highlighted position to a real
                    // repo index; if the filter matches nothing, close without
                    // switching instead of falling back to index 0.
                    let idx = if self.show_repo_filter {
                        self.filtered_repo_indices()
                            .get(self.dropdown_cursor)
                            .copied()
                    } else {
                        // A folder opens or closes, as in the file tree; the
                        // dropdown stays.
                        if self.set_repo_dir_open(self.dropdown_cursor, None) {
                            return vec![];
                        }
                        self.repo_rows()
                            .get(self.dropdown_cursor)
                            .and_then(|row| row.repo)
                    };
                    let events = idx.map(|idx| self.select_repo(idx)).unwrap_or_default();
                    self.repo_dropdown_open = false;
                    self.reset_repo_filter();
                    return events;
                } else {
                    self.branch_dropdown_open = false;
                    self.reset_branch_filter();
                    self.open_repo_dropdown();
                }
                vec![]
            }
            Section::BranchSelector => {
                if self.branch_dropdown_open {
                    // When filtering, resolve the highlighted position to a real
                    // branch index; if the filter matches nothing, close without
                    // changing the view instead of falling back to index 0.
                    let idx = if self.show_branch_filter {
                        self.filtered_branch_indices()
                            .get(self.dropdown_cursor)
                            .copied()
                    } else {
                        Some(self.dropdown_cursor)
                    };
                    let events = idx.map(|idx| self.view_branch(idx)).unwrap_or_default();
                    self.branch_dropdown_open = false;
                    self.reset_branch_filter();
                    return events;
                } else {
                    self.branch_dropdown_open = true;
                    self.repo_dropdown_open = false;
                    self.reset_repo_filter();
                    self.dropdown_cursor = self.shown_branch_index();
                    self.dropdown_scroll = 0;
                }
                vec![]
            }
            Section::Buttons => self.execute_button(),
        }
    }

    /// Check if click column hits the expand/collapse icon of a tree directory node.
    /// Returns `Some((list, tree_idx))` if the click is on a directory icon.
    pub(crate) fn check_dir_icon_click(
        &self,
        vline: usize,
        relative_col: usize,
    ) -> Option<(GroupKind, usize)> {
        let Some(&Row::Node(kind, visible_idx)) = self.rows.get(vline) else {
            return None;
        };
        let ft = &self.group(kind).tree;
        let &tree_idx = ft.visible.get(visible_idx)?;
        if !matches!(ft.tree[tree_idx].kind, tree::TreeNodeKind::Directory { .. }) {
            return None;
        }
        // Rendering layout: "  {prefix}{arrow} /{name}": the mark's column,
        // a space, the prefix, then the arrow.
        let prefix_width = ft.prefixes.get(visible_idx).map(|p| p.width()).unwrap_or(0);
        let icon_end = 2 + prefix_width + 1;
        (relative_col <= icon_end).then_some((kind, tree_idx))
    }

    /// Check if current click is a double-click on the same item
    pub(crate) fn check_double_click(&self, now: std::time::Instant, vline: usize) -> bool {
        self.click_tracker.is_double_click_at(now, &vline)
    }

    /// Reset double-click tracking state
    pub(crate) fn reset_click_state(&mut self) {
        self.click_tracker.reset();
    }

    /// Record click for double-click detection
    pub(crate) fn record_click(&mut self, now: std::time::Instant, vline: usize) {
        self.click_tracker.record_at(now, vline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GitStatusPanel;
    use termide_core::PanelEvent;
    use termide_git::{StagedFile, UnstagedFile};

    /// A panel over a fresh repository with one unstaged and one staged file
    /// listed, cursor on the first file row.
    fn panel_with_files() -> (tempfile::TempDir, GitStatusPanel) {
        let dir = tempfile::tempdir().unwrap();
        termide_git::init_repo(dir.path()).unwrap();
        let mut panel = GitStatusPanel::new_for_repo(dir.path().to_path_buf(), None);
        assert!(panel.repo_manager.current().is_some(), "tempdir is a repo");
        panel.unstaged_files = vec![UnstagedFile {
            path: PathBuf::from("src/lib.rs"),
            status: 'M',
            untracked: false,
        }];
        panel.staged_files = vec![StagedFile {
            path: PathBuf::from("README.md"),
            status: 'M',
        }];
        panel.rebuild_trees();
        panel.current_section = Section::Files;
        panel.cursor = panel.find_nearest_selectable_line(0);
        (dir, panel)
    }

    fn opened_path(events: &[PanelEvent]) -> Option<&PathBuf> {
        match events {
            [PanelEvent::OpenFile(path)] => Some(path),
            _ => None,
        }
    }

    /// Enter on a file row opens the file in the editor — the same gesture
    /// as in the file manager — rather than moving it in or out of the index.
    #[test]
    fn enter_on_a_file_opens_it_instead_of_staging() {
        let (_dir, mut panel) = panel_with_files();
        let repo = panel.repo_manager.current().unwrap().to_path_buf();

        // Directories start expanded, so the file under `src` has a row.
        let file_row = (0..panel.total_virtual_lines())
            .find(|&line| {
                panel.cursor = line;
                matches!(
                    panel.get_selection(),
                    Some(Selection::File(GroupKind::Changes, 0))
                )
            })
            .expect("an unstaged file row");
        panel.cursor = file_row;
        let events = panel.handle_enter_key();
        assert_eq!(
            opened_path(&events),
            Some(&repo.join("src/lib.rs")),
            "{events:?}"
        );
        assert_eq!(panel.unstaged_files.len(), 1, "nothing was staged");

        let staged_row = (0..panel.total_virtual_lines())
            .find(|&line| {
                panel.cursor = line;
                matches!(
                    panel.get_selection(),
                    Some(Selection::File(GroupKind::Staged, 0))
                )
            })
            .expect("a staged file row");
        panel.cursor = staged_row;
        let events = panel.handle_enter_key();
        assert_eq!(
            opened_path(&events),
            Some(&repo.join("README.md")),
            "{events:?}"
        );
        assert_eq!(panel.staged_files.len(), 1, "nothing was unstaged");
    }

    /// A refresh must colour directory rows by their descendants right away,
    /// not only after the user folds one: the aggregate lives in
    /// `node_status`, which the rebuild used to leave empty.
    #[test]
    fn rebuilt_trees_carry_the_directory_aggregate() {
        let (_dir, panel) = panel_with_files();
        let ft = &panel.groups[GroupKind::Changes.index()].tree;
        assert_eq!(ft.node_status.len(), ft.tree.len());
        let src = ft
            .tree
            .iter()
            .position(|node| node.label == "src")
            .expect("`src` directory node");
        assert!(matches!(
            ft.tree[src].kind,
            crate::tree::TreeNodeKind::Directory { .. }
        ));
        assert_eq!(
            ft.node_status[src],
            ('M', false),
            "modified child colours the directory"
        );
    }

    /// The global copy key copies the selected row's path, as the git log
    /// copies its commit hash.
    #[test]
    fn copy_takes_the_selected_rows_path() {
        use termide_core::{CommandResult, Panel, PanelCommand};
        termide_ui::clipboard::use_fake_clipboard("");
        let (_dir, mut panel) = panel_with_files();
        let file_row = (0..panel.total_virtual_lines())
            .find(|&line| {
                panel.cursor = line;
                matches!(
                    panel.get_selection(),
                    Some(Selection::File(GroupKind::Changes, 0))
                )
            })
            .expect("an unstaged file row");
        panel.cursor = file_row;
        assert!(matches!(
            panel.handle_command(PanelCommand::Copy),
            CommandResult::Handled(true)
        ));
        assert_eq!(
            termide_ui::clipboard::paste().as_deref(),
            Some("src/lib.rs")
        );

        panel.cursor = changes_header(&panel);
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::Header(GroupKind::Changes))
        ));
        assert_eq!(panel.selected_path(), None);
    }

    fn nested_panel() -> (tempfile::TempDir, GitStatusPanel) {
        let (dir, mut panel) = panel_with_files();
        panel.unstaged_files = ["src/foo/a.rs", "src/b.rs", "top.rs"]
            .into_iter()
            .map(|path| UnstagedFile {
                path: PathBuf::from(path),
                status: 'M',
                untracked: false,
            })
            .collect();
        panel.staged_files = vec![StagedFile {
            path: PathBuf::from("doc/x.md"),
            status: 'M',
        }];
        panel.rebuild_trees();
        (dir, panel)
    }

    /// The labels of the rows shown, headers left out.
    fn shown(panel: &GitStatusPanel) -> Vec<&str> {
        [
            &panel.groups[GroupKind::Changes.index()].tree,
            &panel.groups[GroupKind::Staged.index()].tree,
        ]
        .into_iter()
        .flat_map(|ft| ft.visible.iter().map(|&i| ft.tree[i].label.as_str()))
        .collect()
    }

    #[test]
    fn fold_all_closes_every_folder_at_every_depth_then_opens_them() {
        let (_dir, mut panel) = nested_panel();
        assert_eq!(shown(&panel).len(), 7);

        panel.toggle_all_folds();
        assert_eq!(shown(&panel), ["src", "top.rs", "doc"]);

        // A folder opened by hand shows its subfolders still folded.
        panel.toggle_dir_expand(GroupKind::Changes, 0);
        assert_eq!(shown(&panel), ["src", "foo", "b.rs", "top.rs", "doc"]);

        // One folder is open, so the key folds again first.
        panel.toggle_all_folds();
        assert_eq!(shown(&panel), ["src", "top.rs", "doc"]);
        panel.toggle_all_folds();
        assert_eq!(shown(&panel).len(), 7);
    }

    #[test]
    fn fold_all_moves_the_cursor_to_the_folder_that_hides_its_row() {
        let (_dir, mut panel) = nested_panel();
        // Rows, staged first: 0 staged header, 1 doc, 2 x.md, then the
        // changes: its header, src, foo, a.rs, b.rs, top.rs.
        let changes = changes_header(&panel);
        assert_eq!(changes, 3);
        panel.cursor = changes + 3;
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::File(GroupKind::Changes, 0))
        ));
        panel.toggle_all_folds();
        // Folding shrinks the staged list too: the changes move up.
        assert_eq!(panel.cursor, changes_header(&panel) + 1);
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::Dir(GroupKind::Changes, 0))
        ));

        panel.toggle_all_folds();
        panel.cursor = 0;
        panel.toggle_all_folds();
        assert!(matches!(
            panel.get_selection(),
            Some(Selection::Header(GroupKind::Staged))
        ));
        // Folded: staged header, doc, changes header, src, top.rs.
        panel.cursor = 4;
        assert_eq!(
            panel.selected_path().as_deref(),
            Some(std::path::Path::new("top.rs"))
        );
        panel.toggle_all_folds();
        assert_eq!(panel.cursor, changes + 5, "top.rs keeps its row by path");
    }

    fn changes_header(panel: &GitStatusPanel) -> usize {
        panel
            .rows
            .iter()
            .position(|row| *row == crate::types::Row::Header(GroupKind::Changes))
            .expect("the changes header")
    }

    #[test]
    fn folders_a_refresh_brings_follow_the_last_fold_all() {
        let (_dir, mut panel) = nested_panel();
        panel.toggle_all_folds();
        panel.unstaged_files.push(UnstagedFile {
            path: PathBuf::from("zzz/new.rs"),
            status: 'M',
            untracked: false,
        });
        panel.rebuild_trees();
        assert_eq!(shown(&panel), ["src", "top.rs", "zzz", "doc"]);
    }

    /// Enter on a directory row still folds and unfolds it.
    #[test]
    fn enter_on_a_directory_toggles_it() {
        let (_dir, mut panel) = panel_with_files();
        let rows_before = panel.total_virtual_lines();
        panel.cursor = (0..rows_before)
            .find(|&line| {
                panel.cursor = line;
                matches!(
                    panel.get_selection(),
                    Some(Selection::Dir(GroupKind::Changes, _))
                )
            })
            .expect("a directory row");
        assert!(panel.handle_enter_key().is_empty());
        assert_ne!(
            panel.total_virtual_lines(),
            rows_before,
            "directory toggled"
        );
    }
}
