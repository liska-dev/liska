//! `liska-tools view <file>`: the Markdown and file viewer.
//!
//! Markdown files are shown by termide's `MarkdownPanel`. Any other text file
//! is shown by [`TextPanel`], which puts the file through termide's shared
//! read-only `Viewer` (cursor, selection, find bar, scrolling) with a layout
//! of numbered, syntax-highlighted lines.
//!
//! Nothing here runs a program or touches the network: a link to a local
//! file opens in this pane, any other link is only named in the status line.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::KeyCode;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use termide_core::{
    KeyChord, LinkTarget, Panel, PanelCommand, PanelEvent, RenderContext, ThemeColors,
};
use termide_highlight::{
    detect_language, global_highlighter, HighlightCache, WHOLE_DOCUMENT_BYTE_LIMIT,
};
use termide_panel_markdown::MarkdownPanel;
use termide_richtext::{Join, Rendered, RowCopy};
use termide_viewer::{Viewer, ViewerPanel};
use unicode_width::UnicodeWidthChar;

use crate::host::{HostCtx, QuitKeys, Tool};

/// The footer text asked for with `--readonly-hint` (SPEC 6.3).
pub const READONLY_HINT: &str = "read-only · set `editor` in config to edit · ? help";

/// The footer otherwise.
const HINT: &str = "ctrl+f find · q quit · ? help";

/// Files larger than this are refused: the viewer lays a file out whole.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// How often the file on disk is checked for a change.
const WATCH_EVERY: Duration = Duration::from_millis(300);

const TAB_WIDTH: usize = 4;

thread_local! {
    /// The language of the file [`TextPanel`] shows. The viewer's layout is a
    /// plain `fn`, so it cannot carry the language; a process shows one file
    /// at a time, and the layout runs on the thread that opened it.
    static LANGUAGE: Cell<Option<&'static str>> = const { Cell::new(None) };
}

pub fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// A text file as numbered, highlighted lines in termide's read-only viewer.
pub struct TextPanel {
    view: Viewer,
}

impl TextPanel {
    pub fn open(path: PathBuf) -> Self {
        LANGUAGE.set(detect_language(&path));
        let mut view = Viewer::new(layout_text);
        view.set_file(path);
        Self { view }
    }
}

impl ViewerPanel for TextPanel {
    fn view(&self) -> &Viewer {
        &self.view
    }

    fn view_mut(&mut self) -> &mut Viewer {
        &mut self.view
    }
}

impl Panel for TextPanel {
    fn name(&self) -> &'static str {
        "text"
    }

    termide_viewer::forward_panel_to_viewer!();

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.view.render(area, buf, ctx, None);
    }

    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        self.handle_viewer_key(chord).unwrap_or_default()
    }
}

/// A line with tabs expanded and other control characters dropped, so the
/// highlighter's offsets are those of the text that is drawn.
fn expand_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let n = TAB_WIDTH - col % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else if !ch.is_control() {
            out.push(ch);
            col += ch.width().unwrap_or(0);
        }
    }
    out
}

/// Cut styled segments into rows at most `budget` columns wide. Always at
/// least one row.
fn wrap_row(segments: Vec<(String, Style)>, budget: usize) -> Vec<Vec<Span<'static>>> {
    let mut rows = vec![Vec::new()];
    let mut used = 0usize;
    for (text, style) in segments {
        let mut piece = String::new();
        for ch in text.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > budget && used > 0 {
                if !piece.is_empty() {
                    let done = std::mem::take(&mut piece);
                    rows.last_mut()
                        .expect("starts with one row")
                        .push(Span::styled(done, style));
                }
                rows.push(Vec::new());
                used = 0;
            }
            piece.push(ch);
            used += w;
        }
        if !piece.is_empty() {
            rows.last_mut()
                .expect("starts with one row")
                .push(Span::styled(piece, style));
        }
    }
    rows
}

/// The viewer layout for a plain text file: a line-number gutter, then the
/// line, highlighted when its language is known, wrapped when too wide.
fn layout_text(src: &str, width: u16, colors: &ThemeColors, is_light: bool) -> Rendered {
    let lines: Vec<String> = src.lines().map(expand_tabs).collect();
    let code = lines.join("\n");
    let digits = lines.len().max(1).to_string().len();
    let gutter = digits + 1;
    let budget = usize::from(width).saturating_sub(gutter).max(1);
    let base = Style::default().fg(colors.fg);
    let number = Style::default().fg(colors.line_numbers);

    // Asking for the highlighter is what loads grammar queries, so it is not
    // touched for a file with no known language.
    let mut cache = LANGUAGE
        .get()
        .filter(|_| code.len() <= WHOLE_DOCUMENT_BYTE_LIMIT)
        .and_then(|language| {
            let mut cache = HighlightCache::new(global_highlighter(), is_light, colors.fg);
            cache.set_syntax(language);
            cache.has_syntax().then(|| {
                cache.set_document(&code);
                cache
            })
        });

    let mut out = Rendered::default();
    for (i, line) in lines.iter().enumerate() {
        let segments: Vec<(String, Style)> = match cache.as_mut() {
            Some(cache) => cache
                .get_line_segments(i, line)
                .iter()
                .map(|(text, style)| (text.to_string(), *style))
                .collect(),
            None => vec![(line.clone(), base)],
        };
        for (k, row) in wrap_row(segments, budget).into_iter().enumerate() {
            let label = if k == 0 {
                format!("{:>digits$} ", i + 1)
            } else {
                " ".repeat(gutter)
            };
            let mut spans = vec![Span::styled(label, number)];
            spans.extend(row);
            out.lines.push(Line::from(spans));
            out.copy.push(RowCopy {
                lead: gutter as u16,
                join: if k == 0 { Join::Break } else { Join::Glued },
            });
        }
    }
    out
}

/// The panel showing the current file.
enum Doc {
    Markdown(MarkdownPanel),
    Text(TextPanel),
}

impl Doc {
    fn viewer(&self) -> &dyn ViewerPanel {
        match self {
            Doc::Markdown(p) => p,
            Doc::Text(p) => p,
        }
    }

    fn viewer_mut(&mut self) -> &mut dyn ViewerPanel {
        match self {
            Doc::Markdown(p) => p,
            Doc::Text(p) => p,
        }
    }
}

/// Size and modification time: enough to notice a save without reading.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Where the reader was in a file they followed a link out of.
struct Visit {
    path: PathBuf,
    rendered: bool,
    top: usize,
    cursor: (usize, usize),
}

pub struct ViewOptions {
    /// Show [`READONLY_HINT`] in the footer.
    pub readonly_hint: bool,
}

pub struct ViewTool {
    doc: Doc,
    path: PathBuf,
    /// Markdown shown rendered rather than as source.
    rendered: bool,
    stamp: Stamp,
    checked: Instant,
    /// The files links were followed from, oldest first.
    back: Vec<Visit>,
    options: ViewOptions,
}

/// Why `path` cannot be shown, if it cannot.
fn refusal(path: &Path) -> Option<String> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) => return Some(format!("{}: {e}", path.display())),
    };
    if meta.is_dir() {
        return Some(format!("{}: is a directory", path.display()));
    }
    if !meta.is_file() {
        return Some(format!("{}: not a regular file", path.display()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Some(format!(
            "{}: too large to view ({} MB, the limit is {} MB)",
            path.display(),
            meta.len() / (1024 * 1024),
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    None
}

fn load(path: &Path, rendered: bool) -> anyhow::Result<Doc> {
    Ok(if rendered {
        Doc::Markdown(MarkdownPanel::new(path.to_path_buf())?)
    } else {
        Doc::Text(TextPanel::open(path.to_path_buf()))
    })
}

impl ViewTool {
    pub fn open(path: &Path, options: ViewOptions) -> anyhow::Result<Self> {
        let path = std::path::absolute(path)?;
        if let Some(why) = refusal(&path) {
            anyhow::bail!(why);
        }
        let rendered = is_markdown(&path);
        Ok(Self {
            doc: load(&path, rendered)?,
            stamp: stamp(&path),
            path,
            rendered,
            checked: Instant::now(),
            back: Vec::new(),
            options,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn view(&self) -> &Viewer {
        self.doc.viewer().view()
    }

    fn here(&self) -> Visit {
        let view = self.view();
        Visit {
            path: self.path.clone(),
            rendered: self.rendered,
            top: view.top,
            cursor: view.cursor,
        }
    }

    /// Replace what is shown. On failure the current file stays.
    fn show(&mut self, path: PathBuf, rendered: bool, host: &mut HostCtx) -> bool {
        if let Some(why) = refusal(&path) {
            host.status(why);
            return false;
        }
        match load(&path, rendered) {
            Ok(doc) => {
                self.doc = doc;
                self.stamp = stamp(&path);
                self.path = path;
                self.rendered = rendered;
                host.redraw();
                true
            }
            Err(e) => {
                host.status(format!("{}: {e}", path.display()));
                false
            }
        }
    }

    /// Open `path` in this pane, remembering where the reader came from.
    fn follow(&mut self, path: PathBuf, host: &mut HostCtx) {
        let from = self.here();
        let rendered = is_markdown(&path);
        if self.show(path, rendered, host) {
            self.back.push(from);
        }
    }

    fn go_back(&mut self, host: &mut HostCtx) {
        let Some(visit) = self.back.pop() else {
            return;
        };
        if self.show(visit.path, visit.rendered, host) {
            // The position is clamped to the document on the next render.
            let view = self.doc.viewer_mut().view_mut();
            view.top = visit.top;
            view.cursor = visit.cursor;
        }
    }

    /// Markdown only: swap between the rendered page and its source.
    fn toggle_source(&mut self, host: &mut HostCtx) {
        if is_markdown(&self.path) {
            self.show(self.path.clone(), !self.rendered, host);
        }
    }
}

impl Tool for ViewTool {
    fn panel(&mut self) -> &mut dyn Panel {
        match &mut self.doc {
            Doc::Markdown(p) => p,
            Doc::Text(p) => p,
        }
    }

    fn panel_ref(&self) -> &dyn Panel {
        match &self.doc {
            Doc::Markdown(p) => p,
            Doc::Text(p) => p,
        }
    }

    fn title(&self) -> String {
        crate::host::short_path(&self.path)
    }

    fn footer(&self) -> Option<String> {
        let hint = if self.options.readonly_hint {
            READONLY_HINT
        } else {
            HINT
        };
        Some(hint.to_string())
    }

    fn help(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("up, down, wheel", "scroll"),
            ("enter, click", "follow a link"),
            ("backspace", "back from a link"),
            ("ctrl+f", "find"),
            ("ctrl+c", "copy the selection"),
            ("q", "quit"),
        ]
    }

    fn footer_right(&self) -> Option<String> {
        let view = self.view();
        view.error.is_none().then(|| view.line_position())
    }

    fn quit_keys(&self) -> QuitKeys {
        let view = self.view();
        let typing = view.find_bar.is_some();
        QuitKeys {
            q: !typing,
            // Ctrl+C copies when there is a selection.
            ctrl_c: !typing && view.anchor.is_none(),
            ctrl_q: true,
        }
    }

    fn wheel_lines(&self) -> i32 {
        3
    }

    fn handle_key(&mut self, chord: KeyChord, host: &mut HostCtx) -> Vec<PanelEvent> {
        let key = chord.canonical;
        let back = matches!(key.code, KeyCode::Backspace | KeyCode::Char('['));
        if back && key.modifiers.is_empty() && self.view().find_bar.is_none() {
            self.go_back(host);
            return Vec::new();
        }
        self.panel().handle_key(chord)
    }

    fn on_event(&mut self, event: PanelEvent, host: &mut HostCtx) {
        match event {
            PanelEvent::OpenLink(LinkTarget::Path(path))
            | PanelEvent::OpenFile(path)
            | PanelEvent::ViewFile(path)
            | PanelEvent::ViewMarkdown(path)
            | PanelEvent::OpenFileAt { path, .. } => self.follow(path, host),
            PanelEvent::SwapActiveToText(_) | PanelEvent::SwapActiveToMarkdown(_) => {
                self.toggle_source(host);
            }
            // The viewer starts no program and makes no request: a link that
            // leaves the machine is named, not opened.
            PanelEvent::OpenLink(target) | PanelEvent::OpenLinkExternal(target) => {
                host.status(format!("not opened (external link): {}", target.text()));
            }
            PanelEvent::NavigateUrl(url) => {
                host.status(format!("not opened (external link): {url}"));
            }
            PanelEvent::OpenExternal(path) => {
                host.status(format!("not opened (external link): {}", path.display()));
            }
            _ => {}
        }
    }

    fn on_tick(&mut self, _host: &mut HostCtx) -> bool {
        if self.checked.elapsed() < WATCH_EVERY {
            return false;
        }
        self.checked = Instant::now();
        let now = stamp(&self.path);
        if now == self.stamp {
            return false;
        }
        self.stamp = now;
        // Re-reads the file and keeps the reader's place; reports whether
        // the content differs.
        self.panel()
            .handle_command(PanelCommand::Reload)
            .needs_redraw()
    }
}

#[cfg(test)]
mod tests;
