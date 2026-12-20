# Features and what tests them

Test files are in `e2e/tests/`. "Not covered" needs a live check or a person.

| Feature (SPEC) | Tests | Not covered |
|---|---|---|
| First run, detach, reattach, several clients, named sessions, window size, restore after restart (4) | `test_session.py` | Restore of running agents |
| Split, focus, zoom, resize, swap, rename, clear, close, context menu (4) | `test_panes.py` | "Send right-clicks to pane", scrollbar dragging |
| Tabs by key, mouse, menu; reorder by drag (4) | `test_tabs.py` | |
| Workspaces, navigator, sidebar, worktrees (4) | `test_workspaces.py` | Opening an existing worktree |
| Selecting, copy mode, scrollback, wide characters (4) | `test_copy.py` | Pasting; Ctrl+C with `copy_on_select = false` |
| Agent status, sidebar, notifications, integrations (4) | `test_agents.py` with `e2e/stand_in_agent.py`; `scripts/smoke/agents.py` | Real agents; the "blocked" state; sounds; opening a notification's target |
| Sidebar collapsing in small windows, agent rows (6.7) | `test_workspaces.py`, `test_agents.py` | The "needs you" state; contrast is a unit test |
| Liska's own look: theme, round frames, pane names, workspace cards (6.7, 6.8) | `test_config.py`, `test_drag.py`, `test_workspaces.py` | Taste: look at the pictures |
| Config reload, settings, themes, popup and shell commands | `test_config.py` | The other settings pages, light and dark switching |
| Shell profiles (6.1) | `test_profiles.py` | Windows and WSL profiles: `scripts/smoke/tool_panes.py` |
| File manager (6.2) | `test_files.py` | Selecting several files, conflict choices, Ctrl+F search |
| Git status and diff (6.2) | `test_git.py` | Repository and branch pickers, stash, unmerged files |
| Viewer and editor (6.2) | `test_view_edit.py` | Replace, very large files |
| Opening files, reuse of the pane, unsaved changes, external editor (6.3) | `test_files.py`, `test_view_edit.py` | `$VISUAL` and `$EDITOR` order |
| Tools in WSL folders (6.4) | | Windows only: `scripts/smoke/tool_panes.py` |
| Command palette, key help (6.5) | `test_palette.py` | |
| Moving panes by mouse (6.6) | `test_drag.py` | Layout changed by another client during a drag |
| Removed features, private files, hostile repositories, image files (5, 7) | `test_security.py` | Other users' access to the socket; Windows |
| Speed and memory (2) | | `scripts/smoke/measure.py` |
