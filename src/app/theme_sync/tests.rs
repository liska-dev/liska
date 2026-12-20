use super::*;
use crate::terminal::{TerminalId, TerminalRuntime};
use crate::terminal_theme::{RgbColor, TerminalTheme};
use bytes::Bytes;
use tokio::sync::mpsc;

const DARK: RgbColor = RgbColor {
    r: 17,
    g: 17,
    b: 17,
};
const LIGHT: RgbColor = RgbColor {
    r: 255,
    g: 255,
    b: 255,
};

fn app() -> App {
    app_with("terminal")
}

/// The theme `terminal` leaves the background to the terminal in every case.
fn app_with(theme: &str) -> App {
    let (_, api_rx) = mpsc::unbounded_channel();
    let mut config = crate::config::Config::default();
    config.theme.name = Some(theme.into());
    App::new(
        &config,
        crate::app::AppPolicy::TEST,
        None,
        api_rx,
        crate::api::EventHub::default(),
    )
}

fn child(app: &mut App) -> (TerminalId, mpsc::Receiver<Bytes>) {
    let (runtime, rx) = TerminalRuntime::test_with_channel(80, 24);
    runtime.apply_host_terminal_theme(app.pane_terminal_theme());
    runtime.apply_host_terminal_appearance(app.pane_host_terminal_appearance());
    runtime.test_process_pty_bytes(b"\x1b[?2031h");
    let id = TerminalId::alloc();
    app.terminal_runtimes.insert(id.clone(), runtime);
    (id, rx)
}

fn background(app: &mut App, color: RgbColor) {
    app.set_host_terminal_theme(TerminalTheme {
        background: Some(color),
        ..app.state.host_terminal_theme
    });
}

fn query(app: &App, id: &TerminalId, request: &[u8]) -> Vec<Bytes> {
    app.terminal_runtimes
        .get(id)
        .unwrap()
        .test_process_pty_bytes(request)
}

#[tokio::test]
async fn appearance_waits_for_background_not_foreground_or_palette() {
    let mut app = app();
    background(&mut app, DARK);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
    let (id, mut rx) = child(&mut app);

    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
    assert!(rx.try_recv().is_err(), "notification must wait for OSC 11");
    let mut theme = app.state.host_terminal_theme;
    theme.foreground = Some(DARK);
    theme.palette[1] = Some(LIGHT);
    app.set_host_terminal_theme(theme);
    assert!(
        rx.try_recv().is_err(),
        "OSC 10/palette must not release the hold"
    );
    assert_eq!(
        query(&app, &id, b"\x1b[?996n"),
        [Bytes::from_static(b"\x1b[?997;1n")]
    );
    background(&mut app, LIGHT);
    assert_eq!(rx.try_recv().unwrap(), b"\x1b[?997;2n"[..]);
    assert_eq!(
        query(&app, &id, b"\x1b]11;?\x07"),
        [Bytes::from_static(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\")]
    );
}

#[tokio::test]
async fn appearance_with_matching_background_is_immediate() {
    let mut app = app();
    background(&mut app, DARK);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
    let (_, mut rx) = child(&mut app);
    background(&mut app, LIGHT);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
    assert_eq!(rx.try_recv().unwrap(), b"\x1b[?997;2n"[..]);
    assert!(app.pending_host_appearance_deadline.is_none());
}

#[tokio::test]
async fn appearance_deadline_bounds_missing_or_inconsistent_background() {
    for missing in [false, true] {
        let mut app = app();
        background(&mut app, DARK);
        app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
        let (_, mut rx) = child(&mut app);
        app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
        if missing {
            app.set_host_terminal_theme(TerminalTheme::default());
        }
        let deadline = app.pending_host_appearance_deadline.unwrap();
        assert!(deadline <= Instant::now() + Duration::from_millis(750));
        assert!(!app.release_host_appearance_if_ready(deadline - Duration::from_nanos(1)));
        assert!(rx.try_recv().is_err());
        assert!(app.release_host_appearance_if_ready(deadline));
        assert_eq!(rx.try_recv().unwrap(), b"\x1b[?997;2n"[..]);
        assert!(!app.release_host_appearance_if_ready(deadline));
    }
}

#[tokio::test]
async fn pane_opened_without_background_during_appearance_hold_answers_and_receives_release() {
    for (outgoing, incoming) in [
        (HostAppearance::Dark, HostAppearance::Light),
        (HostAppearance::Light, HostAppearance::Dark),
    ] {
        let mut app = app();
        app.set_host_terminal_appearance_state(Some(outgoing), true);
        app.set_host_terminal_appearance_state(Some(incoming), true);
        let (id, mut rx) = child(&mut app);
        assert_eq!(
            query(&app, &id, b"\x1b[?996n"),
            [Bytes::from_static(outgoing.color_scheme_report())],
            "a pane opened during the hold must answer with the known outgoing appearance"
        );
        assert!(rx.try_recv().is_err());
        let deadline = app.pending_host_appearance_deadline.unwrap();
        assert!(app.release_host_appearance_if_ready(deadline));
        assert_eq!(rx.try_recv().unwrap(), incoming.color_scheme_report());
        assert_eq!(
            query(&app, &id, b"\x1b[?996n"),
            [Bytes::from_static(incoming.color_scheme_report())]
        );
    }
}

#[tokio::test]
async fn appearance_coalesces_without_extending_deadline() {
    let mut app = app();
    background(&mut app, DARK);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
    let (_, mut rx) = child(&mut app);
    app.set_host_terminal_theme(TerminalTheme::default());
    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
    let deadline = app.pending_host_appearance_deadline;
    // A provenance-only update must not cancel a pending flip either.
    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), false);
    assert_eq!(app.pending_host_appearance_deadline, deadline);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
    assert_eq!(app.pending_host_appearance_deadline, deadline);
    assert!(rx.try_recv().is_err());
    background(&mut app, LIGHT);
    assert_eq!(rx.try_recv().unwrap(), b"\x1b[?997;2n"[..]);
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn appearance_baseline_establish_and_clear_are_immediate() {
    let mut app = app();
    let (id, mut rx) = child(&mut app);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
    assert_eq!(
        query(&app, &id, b"\x1b[?996n"),
        [Bytes::from_static(b"\x1b[?997;1n")]
    );
    assert!(app.pending_host_appearance_deadline.is_none());
    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
    app.set_host_terminal_appearance_state(None, false);
    assert!(app.pending_host_appearance_deadline.is_none());
    assert!(query(&app, &id, b"\x1b[?996n").is_empty());
    assert!(rx.try_recv().is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn pane_created_during_appearance_hold_gets_consistent_pair() {
    let mut app = app();
    app.state.default_shell = "/bin/sh".into();
    background(&mut app, DARK);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), true);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Light), true);
    let index = app
        .create_workspace_with_options(std::env::temp_dir(), false)
        .unwrap();
    let ws = &app.state.workspaces[index];
    let id = ws.terminal_id(ws.tabs[0].root_pane).unwrap().clone();
    assert_eq!(
        query(&app, &id, b"\x1b[?996n"),
        [Bytes::from_static(b"\x1b[?997;1n")]
    );
    assert_eq!(
        query(&app, &id, b"\x1b]11;?\x07"),
        [Bytes::from_static(b"\x1b]11;rgb:1111/1111/1111\x1b\\")]
    );
    background(&mut app, LIGHT);
    assert_eq!(
        query(&app, &id, b"\x1b[?996n"),
        [Bytes::from_static(b"\x1b[?997;2n")]
    );
    assert_eq!(
        query(&app, &id, b"\x1b]11;?\x07"),
        [Bytes::from_static(b"\x1b]11;rgb:ffff/ffff/ffff\x1b\\")]
    );
    for (_, runtime) in app.terminal_runtimes.drain() {
        runtime.shutdown();
    }
}

#[tokio::test]
async fn programs_are_told_the_background_that_is_painted() {
    let asked = |app: &App, id: &TerminalId| {
        let colour = query(app, id, b"\x1b]11;?\x07").remove(0);
        let scheme = query(app, id, b"\x1b[?996n").remove(0);
        (colour, scheme)
    };
    // Solarized's paper in a terminal that is dark.
    let mut app = app_with("solarized-light");
    background(&mut app, DARK);
    app.set_host_terminal_appearance_state(Some(HostAppearance::Dark), false);
    let (id, mut rx) = child(&mut app);
    let light = (
        Bytes::from_static(b"\x1b]11;rgb:fdfd/f6f6/e3e3\x1b\\"),
        Bytes::from_static(b"\x1b[?997;2n"),
    );
    assert_eq!(asked(&app, &id), light);

    // Another theme reaches the programs that run, and tells those that asked.
    app.state.theme_runtime.manual_name = "liska".into();
    assert!(app.refresh_effective_app_theme());
    assert_eq!(rx.try_recv().unwrap(), b"\x1b[?997;1n"[..]);
    assert_eq!(asked(&app, &id).0, b"\x1b]11;rgb:1111/1111/1111\x1b\\"[..]);
    app.state.theme_runtime.manual_name = "solarized-light".into();
    assert!(app.refresh_effective_app_theme());
    assert_eq!(asked(&app, &id), light);
}

#[tokio::test]
async fn a_previewed_theme_is_shown_and_told_to_the_tools_but_not_kept() {
    let mut app = app_with("liska");
    background(&mut app, DARK);
    let chosen = app.state.palette.clone();
    let told = || std::fs::read_to_string(crate::tools::theme_preview_path()).ok();
    for name in ["dracula", "solarized-light", "gruvbox"] {
        app.set_theme_preview(Some(name.into())).unwrap();
        let shown = crate::app::state::Palette::from_name(name).unwrap();
        assert_eq!(app.state.palette, shown, "{name}");
        assert_eq!(told().as_deref(), Some(name));
    }
    // A reload while somebody looks, as when the theme is chosen, changes
    // nothing on the screen.
    app.state.theme_runtime.manual_name = "gruvbox".into();
    assert!(!app.refresh_effective_app_theme());
    app.set_theme_preview(None).unwrap();
    assert_eq!(app.state.theme_name, "gruvbox");
    assert_eq!(told(), None);

    app.state.theme_runtime.manual_name = "liska".into();
    assert!(app.refresh_effective_app_theme());
    assert_eq!(app.state.palette, chosen);
    assert!(app.set_theme_preview(Some("no such theme".into())).is_err());
    assert_eq!(app.state.palette, chosen);
    assert_eq!(told(), None);
}
