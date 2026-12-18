//! The shared tool host: what termide's application shell gives a panel,
//! for one panel filling the whole terminal.
//!
//! A tool is anything implementing [`Tool`]: it owns a termide
//! [`Panel`](termide_core::Panel) and answers the few questions the host
//! cannot answer generically. The host owns the event loop, the frame and
//! title, input routing, the tick, dialogs and status messages.
//!
//! [`Host`] holds no terminal: it renders into a ratatui `Buffer` and takes
//! crossterm events, so it is driven by [`run`] in production and by a
//! `TestBackend`/`Buffer` in tests.

mod dialogs;
pub mod progress;
mod terminal;
pub mod watch;

use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};
use termide_config::Config;
use termide_core::{
    KeyChord, Panel, PanelCommand, PanelConfig, PanelEvent, RenderContext, ThemeColors,
};
use termide_keyboard::{KeyNormalizer, KeyboardCaps};
use termide_modal::{ActiveModal, ModalOutput, ModalResult};
use termide_theme::Theme;

pub use dialogs::ModalToken;
pub use terminal::run;

/// How often [`Tool::on_tick`] and the panel's own `tick` run.
pub const TICK: Duration = Duration::from_millis(100);

/// How long a status message stays on the bottom border.
const STATUS_TTL: Duration = Duration::from_secs(4);

/// Which keys end the program right now. Asked before every key press, so a
/// tool can keep `q` for itself while a text field has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuitKeys {
    pub q: bool,
    pub ctrl_c: bool,
    pub ctrl_q: bool,
}

impl QuitKeys {
    pub const ALL: Self = Self {
        q: true,
        ctrl_c: true,
        ctrl_q: true,
    };
    /// For tools that take typed text (an editor): only Ctrl+Q.
    pub const CTRL_Q: Self = Self {
        q: false,
        ctrl_c: false,
        ctrl_q: true,
    };
}

/// One tool pane: a termide panel plus the glue the host needs.
///
/// Only [`Tool::panel`] and [`Tool::panel_ref`] are required. Everything a
/// panel asks for through the generic `PanelEvent`s (messages, errors,
/// confirm / input / select prompts, clipboard, redraw, close) is serviced by
/// the host and answered with the matching `PanelCommand`. The rest reaches
/// the tool through [`Tool::on_event`].
pub trait Tool {
    fn panel(&mut self) -> &mut dyn Panel;
    fn panel_ref(&self) -> &dyn Panel;

    /// The frame title.
    fn title(&self) -> String {
        self.panel_ref().title()
    }

    /// A hint drawn on the left of the bottom border.
    fn footer(&self) -> Option<String> {
        None
    }

    /// Short text drawn on the right of the bottom border (a position).
    fn footer_right(&self) -> Option<String> {
        None
    }

    fn quit_keys(&self) -> QuitKeys {
        QuitKeys::ALL
    }

    /// Lines per wheel notch handed to `Panel::handle_wheel`.
    fn wheel_lines(&self) -> i32 {
        1
    }

    /// A key press that did not quit. The default gives it to the panel; a
    /// tool overrides this to add keys of its own.
    fn handle_key(&mut self, chord: KeyChord, _host: &mut HostCtx) -> Vec<PanelEvent> {
        self.panel().handle_key(chord)
    }

    /// A panel event the host does not service itself (open a file, follow a
    /// link, git operations...). Ignored by default.
    fn on_event(&mut self, _event: PanelEvent, _host: &mut HostCtx) {}

    /// A dialog the panel wants that is not expressed as a `PanelEvent`:
    /// termide's `take_modal_request`. The token is handed back, untouched,
    /// to [`Tool::on_modal_result`] with the answer.
    fn take_modal(&mut self) -> Option<(Box<dyn Any>, ActiveModal)> {
        None
    }

    /// The answer to a dialog opened through [`Tool::take_modal`] or
    /// [`HostCtx::open_modal`].
    fn on_modal_result(
        &mut self,
        _token: Box<dyn Any>,
        _result: ModalResult<ModalOutput>,
        _host: &mut HostCtx,
    ) {
    }

    /// Drawn over the panel and under any dialog: a progress box for work
    /// in the background (see [`progress`]). Nothing by default.
    fn render_overlay(&mut self, _area: Rect, _buf: &mut Buffer, _theme: &Theme) {}

    /// A dialog opened by the tool is on screen: called after every key or
    /// mouse event it took and on every tick, so the tool can act on changes
    /// made inside it or feed it results that arrive later. Return `true`
    /// when the dialog changed.
    fn on_modal_poll(&mut self, _token: &mut dyn Any, _modal: &mut ActiveModal) -> bool {
        false
    }

    /// Runs every [`TICK`], before the panel's own `tick`: file watching and
    /// other polling. Return `true` when the screen changed.
    fn on_tick(&mut self, _host: &mut HostCtx) -> bool {
        false
    }
}

/// What a tool may ask of the host from inside a callback. Requests are
/// queued and carried out when the callback returns.
#[derive(Default)]
pub struct HostCtx {
    quit: bool,
    dirty: bool,
    status: Option<(String, bool)>,
    modals: Vec<(ModalToken, ActiveModal)>,
    events: Vec<PanelEvent>,
}

impl HostCtx {
    /// End the program after this callback.
    pub fn quit(&mut self) {
        self.quit = true;
    }

    pub fn redraw(&mut self) {
        self.dirty = true;
    }

    /// Show a short message on the bottom border for a few seconds.
    pub fn status(&mut self, message: impl Into<String>) {
        self.status = Some((message.into(), false));
    }

    /// Show an error in a dialog the user dismisses.
    pub fn error(&mut self, message: impl Into<String>) {
        self.status = Some((message.into(), true));
    }

    /// Open a dialog; its answer comes to [`Tool::on_modal_result`] with
    /// `token`.
    pub fn open_modal(&mut self, token: Box<dyn Any>, modal: ActiveModal) {
        self.modals.push((ModalToken::Tool(token), modal));
    }

    /// Feed panel events back through the host, as if the panel had returned
    /// them (to raise a `ShowConfirm` from the tool, for example).
    pub fn emit(&mut self, event: PanelEvent) {
        self.events.push(event);
    }
}

/// Settings shared by every tool. Built once in `main`.
pub struct HostOptions {
    /// Theme name; `None` takes termide's default.
    pub theme: Option<String>,
}

/// The host for one tool. Terminal-free: see the module docs.
pub struct Host<T: Tool> {
    tool: T,
    config: Arc<Config>,
    theme: &'static Theme,
    colors: ThemeColors,
    panel_config: PanelConfig,
    normalizer: KeyNormalizer,
    /// The dialog on screen and what to do with its answer.
    modal: Option<(ModalToken, ActiveModal)>,
    /// Dialogs asked for while one was open.
    waiting: VecDeque<(ModalToken, ActiveModal)>,
    status: Option<(String, Instant)>,
    /// The whole screen and the panel's part of it, as last drawn.
    area: Rect,
    inner: Rect,
    dirty: bool,
    quit: bool,
    /// Set from outside the event loop to end the program: by SIGTERM and
    /// SIGHUP when run on a terminal (see [`run`]).
    stop: Arc<AtomicBool>,
}

impl<T: Tool> Host<T> {
    pub fn new(tool: T, options: &HostOptions) -> Self {
        // English only: never follow the system locale.
        let _ = termide_i18n::init_with_language("en");
        let mut config = Config::default();
        // `Config::default()` leaves every key binding unset; this fills them.
        config.normalize();
        if let Some(name) = &options.theme {
            config.general.theme.clone_from(name);
        }
        // Liska's own colours (`LISKA_CONFIG_PATH`), unless a theme was
        // named outright.
        let look = match options.theme {
            Some(_) => crate::theme_config::Look::default(),
            None => crate::theme_config::from_env(),
        };
        let theme: &'static Theme = match look.theme {
            Some(theme) => Box::leak(Box::new(theme)),
            None => Theme::get_by_name(&config.general.theme),
        };
        Self {
            tool,
            colors: ThemeColors::from(theme),
            config: Arc::new(config),
            theme,
            panel_config: PanelConfig::default(),
            normalizer: KeyNormalizer::new(KeyboardCaps::default()),
            modal: None,
            waiting: VecDeque::new(),
            status: look.warning.map(|warning| (warning, Instant::now())),
            area: Rect::default(),
            inner: Rect::default(),
            dirty: true,
            quit: false,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn tool(&self) -> &T {
        &self.tool
    }

    pub fn tool_mut(&mut self) -> &mut T {
        &mut self.tool
    }

    /// The tool asked to end, a quit key was pressed, or the process was
    /// told to stop.
    pub fn should_quit(&self) -> bool {
        self.quit || self.stopped()
    }

    /// The flag that ends the program when set, whatever the tool is doing:
    /// no question is asked and nothing is saved. The core ends a tool to
    /// reuse its pane (`CORE_CONTRACT.md`), so this must hold for every
    /// tool; an editor's saves are atomic, so the file on disk stays whole.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }

    /// Whether [`Host::stop_flag`] was set.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Whether something changed since the last [`Host::render`].
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The dialog on screen, if any.
    pub fn modal(&self) -> Option<&ActiveModal> {
        self.modal.as_ref().map(|(_, modal)| modal)
    }

    /// Draw one frame: border, title, the panel, the footer, then the dialog.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer) {
        self.dirty = false;
        self.area = area;
        if area.width < 3 || area.height < 3 {
            self.inner = Rect::default();
            return;
        }
        let theme = self.theme;
        let border = Style::default().fg(theme.accented_fg).bg(theme.bg);
        let title = format!(" {} ", self.tool.title());
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(border)
            .title(Line::from(Span::styled(title, border)));
        let inner = block.inner(area);
        self.inner = inner;
        block.render(area, buf);
        buf.set_style(inner, Style::default().fg(theme.fg).bg(theme.bg));

        let ctx = RenderContext {
            theme: &self.colors,
            config: &self.panel_config,
            is_focused: self.modal.is_none(),
            panel_index: 0,
            terminal_width: area.width,
            terminal_height: area.height,
            border_left_x: Some(area.x),
            border_right_x: Some(area.x + area.width - 1),
            border_bottom_y: Some(area.y + area.height - 1),
        };
        let panel = self.tool.panel();
        panel.prepare_render(theme, &self.config);
        panel.render(inner, buf, &ctx);

        self.render_footer(area, buf);
        self.tool.render_overlay(area, buf, theme);

        if let Some((_, modal)) = self.modal.as_mut() {
            modal.render(area, buf, theme);
        }
    }

    /// The bottom border: a status message or the tool's hint on the left,
    /// the tool's position text on the right.
    fn render_footer(&mut self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let y = area.y + area.height - 1;
        let room = area.width.saturating_sub(4);
        if self
            .status
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= STATUS_TTL)
        {
            self.status = None;
        }
        let mut right_width = 0u16;
        if let Some(text) = self.tool.footer_right() {
            let text = format!(" {text} ");
            let width = Line::from(text.as_str()).width() as u16;
            if width <= room {
                right_width = width;
                let x = area.x + area.width - 2 - width;
                let style = Style::default().fg(theme.accented_fg).bg(theme.bg);
                buf.set_line(x, y, &Line::styled(text, style), width);
            }
        }
        let left = match &self.status {
            Some((message, _)) => Some((message.clone(), theme.fg)),
            None => self.tool.footer().map(|hint| (hint, theme.disabled)),
        };
        if let Some((text, fg)) = left {
            let text = format!(" {} ", text.replace(['\n', '\r'], " "));
            let room = room.saturating_sub(right_width);
            let style = Style::default().fg(fg).bg(theme.bg);
            buf.set_line(area.x + 2, y, &Line::styled(text, style), room);
        }
    }

    /// One terminal event.
    pub fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) => {
                if key.kind == KeyEventKind::Release || matches!(key.code, KeyCode::Modifier(_)) {
                    return;
                }
                self.dirty = true;
                self.handle_key(key);
            }
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            Event::Paste(text) => {
                self.dirty = true;
                if let Some((_, modal)) = self.modal.as_mut() {
                    modal.handle_paste(&text);
                } else {
                    self.tool
                        .panel()
                        .handle_command(PanelCommand::PasteText { text });
                }
            }
            Event::Resize(..) => self.dirty = true,
            Event::FocusGained | Event::FocusLost => {
                let focused = matches!(event, Event::FocusGained);
                let result = self
                    .tool
                    .panel()
                    .handle_command(PanelCommand::SetHostFocus { focused });
                self.dirty |= result.needs_redraw();
            }
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        let chord = KeyChord::new(key, &self.normalizer);
        let quit = self.tool.quit_keys();
        let ctrl = key.modifiers == KeyModifiers::CONTROL;
        // Ctrl+Q, when the tool leaves it to the host, quits even from a
        // dialog; the other quit keys belong to the dialog while one is up.
        if quit.ctrl_q && ctrl && key.code == KeyCode::Char('q') {
            self.quit = true;
            return;
        }
        if let Some((_, modal)) = self.modal.as_mut() {
            match modal.handle_key_erased(chord) {
                Ok(Some(result)) => self.finish_modal(result),
                Ok(None) => self.poll_modal(),
                Err(e) => {
                    self.modal = None;
                    self.set_status(format!("dialog failed: {e}"));
                }
            }
            return;
        }
        if (quit.ctrl_c && ctrl && key.code == KeyCode::Char('c'))
            || (quit.q && key.modifiers.is_empty() && key.code == KeyCode::Char('q'))
        {
            self.quit = true;
            return;
        }
        let mut ctx = HostCtx::default();
        let events = self.tool.handle_key(chord, &mut ctx);
        self.apply(ctx);
        self.process(events);
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if let Some((_, modal)) = self.modal.as_mut() {
            self.dirty = true;
            match modal.handle_mouse_erased(mouse, self.area) {
                Ok(Some(result)) => self.finish_modal(result),
                Ok(None) => self.poll_modal(),
                Err(e) => {
                    self.modal = None;
                    self.set_status(format!("dialog failed: {e}"));
                }
            }
            return;
        }
        let inner = self.inner;
        let step = self.tool.wheel_lines();
        let panel = self.tool.panel();
        let events = match mouse.kind {
            MouseEventKind::ScrollDown => panel.handle_wheel(mouse, step, inner),
            MouseEventKind::ScrollUp => panel.handle_wheel(mouse, -step, inner),
            // Pointer motion without a button redraws nothing by itself.
            MouseEventKind::Moved => panel.handle_mouse(mouse, inner),
            _ => {
                self.dirty = true;
                panel.handle_mouse(mouse, inner)
            }
        };
        self.process(events);
    }

    /// The periodic tick: the tool's polling, the panel's background work,
    /// and expiry of the status message.
    pub fn tick(&mut self) {
        let mut ctx = HostCtx::default();
        if self.tool.on_tick(&mut ctx) {
            self.dirty = true;
        }
        self.apply(ctx);
        self.poll_modal();
        let events = self.tool.panel().tick();
        self.process(events);
        if self
            .status
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= STATUS_TTL)
        {
            self.status = None;
            self.dirty = true;
        }
    }

    /// Let the tool look at its own dialog while it is open.
    fn poll_modal(&mut self) {
        if let Some((ModalToken::Tool(token), modal)) = self.modal.as_mut() {
            if self.tool.on_modal_poll(token.as_mut(), modal) {
                self.dirty = true;
            }
        }
    }

    fn set_status(&mut self, message: String) {
        self.status = Some((message, Instant::now()));
        self.dirty = true;
    }

    /// Carry out what a tool callback asked for.
    fn apply(&mut self, ctx: HostCtx) {
        let HostCtx {
            quit,
            dirty,
            status,
            modals,
            events,
        } = ctx;
        self.quit |= quit;
        self.dirty |= dirty;
        match status {
            Some((message, true)) => self.open(ModalToken::None, dialogs::error(message)),
            Some((message, false)) => self.set_status(message),
            None => {}
        }
        for (token, modal) in modals {
            self.open(token, modal);
        }
        if !events.is_empty() {
            self.process(events);
        }
    }

    /// Service the events a panel returned.
    fn process(&mut self, events: Vec<PanelEvent>) {
        for event in events {
            self.dirty = true;
            match event {
                PanelEvent::NeedsRedraw | PanelEvent::RequestAttention => {}
                PanelEvent::ClosePanel => self.quit = true,
                PanelEvent::ShowMessage(message) => self.set_status(message),
                PanelEvent::SetStatusMessage {
                    message,
                    is_error: false,
                } => self.set_status(message),
                PanelEvent::ClearStatus => self.status = None,
                PanelEvent::ShowError(message)
                | PanelEvent::SetStatusMessage {
                    message,
                    is_error: true,
                } => self.open(ModalToken::None, dialogs::error(message)),
                PanelEvent::CopyToClipboard(text) => {
                    if let Err(e) = termide_clipboard::copy(&text) {
                        self.set_status(format!("copy failed: {e}"));
                    }
                }
                other => match dialogs::from_event(other) {
                    Ok((token, modal)) => self.open(token, modal),
                    Err(other) => {
                        let mut ctx = HostCtx::default();
                        self.tool.on_event(other, &mut ctx);
                        self.apply(ctx);
                    }
                },
            }
        }
        while let Some((token, modal)) = self.tool.take_modal() {
            self.open(ModalToken::Tool(token), modal);
        }
    }

    fn open(&mut self, token: ModalToken, modal: ActiveModal) {
        self.dirty = true;
        if self.modal.is_some() {
            self.waiting.push_back((token, modal));
        } else {
            self.modal = Some((token, modal));
        }
    }

    /// The dialog on screen was answered or dismissed: route the answer and
    /// bring up the next dialog waiting.
    fn finish_modal(&mut self, result: ModalResult<ModalOutput>) {
        let Some((token, _)) = self.modal.take() else {
            return;
        };
        self.modal = self.waiting.pop_front();
        self.dirty = true;
        match token {
            ModalToken::Tool(token) => {
                let mut ctx = HostCtx::default();
                self.tool.on_modal_result(token, result, &mut ctx);
                self.apply(ctx);
            }
            token => {
                if let Some(command) = dialogs::answer(token, &result) {
                    self.tool.panel().handle_command(command);
                }
            }
        }
        // The answer may have made the panel ask for something more.
        self.process(Vec::new());
    }
}

#[cfg(test)]
mod tests;
