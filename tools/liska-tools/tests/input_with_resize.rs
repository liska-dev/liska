//! Input that arrives together with a resize is read at once
//! (`vendor/crossterm.patches.md`, 0001).
//!
//! Liska resizes a pane and tells its program where the focus is in one step,
//! so the window-size signal and the focus report reach a tool at the same
//! moment. crossterm used to hand out the resize and leave the report unread
//! until the next keypress: a tool that got none kept looking focused.
//!
//! The test runs itself a second time on a pseudo-terminal of its own. There
//! the signal, then the input, are both waiting before crossterm looks.
#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event};

const CHILD: &str = "LISKA_TOOLS_TEST_RESIZE_CHILD";
const NAME: &str = "input_that_comes_with_a_resize_is_read_at_once";

#[test]
fn input_that_comes_with_a_resize_is_read_at_once() {
    if std::env::var_os(CHILD).is_some() {
        child();
        return;
    }
    let (master, slave) = openpty();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([NAME, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave));
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        command.pre_exec(|| {
            // The pseudo-terminal becomes the child's own terminal.
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut process = command.spawn().unwrap();
    // The slave ends stay with the child only.
    drop(command);
    let mut master = std::fs::File::from(master);
    let mut seen = read_until(&mut master, "READY", String::new());
    master.write_all(b"\x1b[O").unwrap();
    seen = read_until(&mut master, " END", seen);
    let _ = process.wait();
    let events = seen
        .split("EVENTS ")
        .nth(1)
        .unwrap_or_else(|| panic!("no events from the child:\n{seen}"));
    assert!(
        events.contains("FocusLost") && events.contains("Resize"),
        "the focus report or the resize was not read: {events}"
    );
}

/// The second run: signal, then input, then look.
fn child() {
    crossterm::terminal::enable_raw_mode().unwrap();
    // crossterm makes its reader, and starts listening for the signal, on
    // the first look.
    assert!(!event::poll(Duration::ZERO).unwrap());
    // SAFETY: raising a signal that crossterm handles.
    unsafe { libc::raise(libc::SIGWINCH) };
    say("READY");
    // Wait until the input is there, without reading it.
    let mut stdin = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut stdin, 1, 10_000) };
    let mut events: Vec<Event> = Vec::new();
    while event::poll(Duration::from_millis(500)).unwrap() {
        events.push(event::read().unwrap());
    }
    crossterm::terminal::disable_raw_mode().unwrap();
    say(&format!("EVENTS {events:?} END"));
}

fn say(text: &str) {
    let mut out = std::io::stdout();
    write!(out, "{text}\r\n").unwrap();
    out.flush().unwrap();
}

fn openpty() -> (OwnedFd, OwnedFd) {
    let (mut master, mut slave) = (0, 0);
    let size = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: two out-pointers and a valid size; no name or termios wanted.
    let made = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            &size,
        )
    };
    assert_eq!(made, 0, "openpty: {}", std::io::Error::last_os_error());
    // SAFETY: both were just opened and are owned by nobody else.
    unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
}

/// What the child wrote, until `marker` or for at most twenty seconds.
fn read_until(master: &mut std::fs::File, marker: &str, mut seen: String) -> String {
    let end = Instant::now() + Duration::from_secs(20);
    let mut chunk = [0u8; 4096];
    while !seen.contains(marker) && Instant::now() < end {
        let mut ready = libc::pollfd {
            fd: master.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut ready, 1, 100) } <= 0 {
            continue;
        }
        match master.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => seen.push_str(&String::from_utf8_lossy(&chunk[..n])),
        }
    }
    seen
}
