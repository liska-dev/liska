//! The real terminal: setup, the event loop, and restoring the screen on
//! exit and on panic.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event,
};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

use super::{Host, HostOptions, Tool, TICK};

/// Set while the terminal is in raw mode on the alternate screen.
static ACTIVE: AtomicBool = AtomicBool::new(false);

fn enter() -> io::Result<()> {
    enable_raw_mode()?;
    ACTIVE.store(true, Ordering::SeqCst);
    crossterm::execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableFocusChange,
        EnableBracketedPaste
    )
}

/// Put the terminal back. Safe to call twice and from the panic hook.
fn restore() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut out = io::stdout();
    let _ = crossterm::execute!(
        out,
        DisableBracketedPaste,
        DisableFocusChange,
        DisableMouseCapture,
        LeaveAlternateScreen,
        crossterm::cursor::Show
    );
    let _ = disable_raw_mode();
    let _ = out.flush();
}

/// Restores the terminal when dropped, so every way out of [`run`] does.
struct Guard;

impl Drop for Guard {
    fn drop(&mut self) {
        restore();
    }
}

/// Run `tool` full-screen until it quits.
pub fn run<T: Tool>(tool: T, options: &HostOptions) -> anyhow::Result<()> {
    let mut host = Host::new(tool, options);
    if crate::core_link::CoreLink::from_env().is_some() {
        host.without_frame();
    }

    // A panic must not leave the pane in raw mode on the alternate screen
    // with the message lost: restore first, then report as usual.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        previous(info);
    }));

    // The core ends a tool process to reuse its pane, and a closed terminal
    // hangs up: leave the loop, restore the terminal and exit, without a
    // question and without saving (CORE_CONTRACT.md).
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        let _ = signal_hook::flag::register(signal, host.stop_flag());
    }

    enter()?;
    let _guard = Guard;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    let mut last_tick = Instant::now();
    let mut drawn = terminal.size()?;
    while !host.should_quit() {
        if host.is_dirty() {
            let frame = terminal.draw(|frame| {
                let area = frame.area();
                host.render(area, frame.buffer_mut());
            })?;
            drawn = frame.area.as_size();
        }
        let wait = TICK.saturating_sub(last_tick.elapsed());
        if event::poll(wait)? {
            // Take everything already queued before drawing again, so a burst
            // of wheel or key-repeat events costs one frame.
            loop {
                host.handle_event(event::read()?);
                if host.should_quit() || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            host.tick();
            // Nobody listens for a resize before the first `poll`: a pane that
            // changes while its tool starts would stay half drawn.
            let size = terminal.size()?;
            if size != drawn {
                host.handle_event(Event::Resize(size.width, size.height));
            }
        }
    }
    if host.stopped() {
        // Told to end: an "open" asked for just before is not carried out.
        let _ = crate::core_link::take_pending();
    }
    Ok(())
}
