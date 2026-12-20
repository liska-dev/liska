//! Times a terminal program in a real pseudo-console, on Windows and Unix.
//!
//! ```text
//! console_harness [--hold SECONDS] [--until TEXT] [--record FILE] [--input FILE]
//!     -- <program> [args...]
//! ```
//!
//! Starts the program at 200x50, answers the terminal queries it would
//! otherwise wait on, and prints when output first arrived
//! and when the screen was complete: the last output before a quiet period, or
//! the moment TEXT appeared. `--hold` keeps the program running afterwards so
//! its memory can be read, `--record` writes down everything it draws, also then,
//! and what is added to the `--input` file is typed into it. On Windows the first bytes come from the console
//! host, so only the completion time says something about the program.

use std::io::{Read, Write};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, CommandBuilder, PtySize};

const QUIET: Duration = Duration::from_millis(400);
const LIMIT: Duration = Duration::from_secs(30);
/// Device attributes, asked by Liska, and the cursor position, which the
/// Windows console host asks at startup and waits for.
const QUERIES: &[(&[u8], &[u8])] = &[
    (b"\x1b[c", b"\x1b[?62;c"),
    (b"\x1b[0c", b"\x1b[?62;c"),
    (b"\x1b[6n", b"\x1b[1;1R"),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut hold = Duration::ZERO;
    let mut until = None;
    let mut record = None;
    let mut input = None;
    let mut args = std::env::args().skip(1);
    let program = loop {
        match args.next().as_deref() {
            Some("--hold") => {
                hold = Duration::from_secs_f64(args.next().ok_or("--hold N")?.parse()?)
            }
            Some("--until") => until = Some(args.next().ok_or("--until TEXT")?.into_bytes()),
            Some("--record") => {
                record = Some(std::fs::File::create(args.next().ok_or("--record FILE")?)?)
            }
            Some("--input") => {
                input = Some(std::fs::File::open(args.next().ok_or("--input FILE")?)?)
            }
            Some("--") => break args.next(),
            other => break other.map(str::to_owned),
        }
    }
    .ok_or(
        "usage: console_harness [--hold N] [--until TEXT] [--record FILE] [--input FILE] -- <program> [args...]",
    )?;

    let pair = native_pty_system().openpty(PtySize {
        rows: 50,
        cols: 200,
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.cwd(std::env::current_dir()?);
    let mut reader = pair.master.try_clone_reader()?;
    let writer = Arc::new(Mutex::new(pair.master.take_writer()?));

    let start = Instant::now();
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let (sender, chunks) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = [0; 65536];
        while let Ok(len @ 1..) = reader.read(&mut buffer) {
            if let Some(file) = record.as_mut() {
                let _ = file.write_all(&buffer[..len]);
            }
            if sender
                .send((Instant::now(), buffer[..len].to_vec()))
                .is_err()
            {
                break;
            }
        }
    });

    if let Some(mut input) = input {
        let writer = Arc::clone(&writer);
        std::thread::spawn(move || {
            let mut typed = Vec::new();
            // At the end of the file `read` gives nothing until more is added.
            while input.read_to_end(&mut typed).is_ok() {
                let mut writer = writer.lock().unwrap();
                if writer
                    .write_all(&typed)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
                drop(writer);
                typed.clear();
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }

    let (mut first, mut last, mut output) = (None, start, Vec::new());
    let mut found = false;
    while start.elapsed() < LIMIT {
        let wait = if first.is_some() && until.is_none() {
            QUIET
        } else {
            LIMIT
        };
        match chunks.recv_timeout(wait.min(LIMIT.saturating_sub(start.elapsed()))) {
            Ok((at, chunk)) => {
                for (query, reply) in QUERIES {
                    if contains(&chunk, query) {
                        writer.lock().unwrap().write_all(reply)?;
                    }
                }
                first.get_or_insert(at);
                last = at;
                output.extend_from_slice(&chunk);
                found = until.as_deref().is_some_and(|text| contains(&output, text));
                if found {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let ms = |at: Instant| at.duration_since(start).as_millis();
    println!(
        "first_ms={} complete_ms={} bytes={}{}",
        first.map_or(-1, |at| ms(at) as i64),
        ms(last),
        output.len(),
        if until.is_some() && !found {
            " text_not_found"
        } else {
            ""
        }
    );
    // Keep draining, or the program blocks on a full console buffer.
    let end = Instant::now() + hold;
    while let Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) =
        chunks.recv_timeout(Duration::from_millis(100))
    {
        // A Windows console stays open after its program, so look at that too.
        if Instant::now() >= end || child.try_wait()?.is_some() {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|part| part == needle)
}
