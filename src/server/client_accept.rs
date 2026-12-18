use std::io;
use std::sync::{atomic::AtomicBool, atomic::Ordering, Arc};

use interprocess::local_socket::traits::{Listener as _, Stream as _};
use tokio::sync::mpsc;
use tracing::{debug, error, warn};

use crate::ipc::LocalListener;
use crate::server::client_transport::{self, ServerEvent};

/// Wakes the headless loop as soon as a client connects to the listener.
///
/// The listener stays a non-blocking std socket that the loop drains with
/// [`accept_pending_client_connections`]; this only registers its descriptor
/// with the runtime's reactor, so an idle server sleeps in the reactor and is
/// woken by the kernel instead of polling on a timer.
pub(crate) struct ClientListenerWake {
    ready: Option<tokio::io::unix::AsyncFd<std::os::fd::RawFd>>,
    unavailable: bool,
}

impl ClientListenerWake {
    pub(crate) fn new() -> Self {
        Self {
            ready: None,
            unavailable: false,
        }
    }

    /// Registers `listener` with the current runtime if that has not happened
    /// yet. Must be called from inside the runtime. On failure the caller's
    /// periodic wake remains the only accept trigger.
    pub(crate) fn ensure_registered(&mut self, listener: &LocalListener) {
        use std::os::fd::{AsFd as _, AsRawFd as _};

        if self.ready.is_some() || self.unavailable {
            return;
        }
        let LocalListener::UdSocket(listener) = listener;
        match tokio::io::unix::AsyncFd::with_interest(
            listener.as_fd().as_raw_fd(),
            tokio::io::Interest::READABLE,
        ) {
            Ok(ready) => self.ready = Some(ready),
            Err(err) => {
                warn!(err = %err, "client listener wake unavailable; falling back to polling");
                self.unavailable = true;
            }
        }
    }

    /// Forgets the registered listener. Call before the listener is replaced
    /// or closed so the reactor never watches a recycled descriptor.
    pub(crate) fn reset(&mut self) {
        self.ready = None;
        self.unavailable = false;
    }

    /// Resolves when the registered listener has a connection to accept.
    /// Never resolves when nothing is registered.
    ///
    /// Readiness is cleared before returning, so the caller must drain the
    /// listener until it would block; a connection arriving after that drain
    /// raises readiness again.
    pub(crate) async fn wait(&self) {
        if let Some(ready) = self.ready.as_ref() {
            match ready.readable().await {
                Ok(mut guard) => {
                    guard.clear_ready();
                    return;
                }
                Err(err) => {
                    warn!(err = %err, "client listener readiness failed");
                }
            }
        }
        std::future::pending::<()>().await
    }
}

/// Accepts pending thin-client connections and starts their handshake readers.
pub(crate) fn accept_pending_client_connections(
    listener: &LocalListener,
    next_client_id: &mut u64,
    should_quit: &Arc<AtomicBool>,
    server_event_tx: &mpsc::Sender<ServerEvent>,
) -> io::Result<()> {
    loop {
        if should_quit.load(Ordering::Acquire) {
            break;
        }
        match listener.accept() {
            Ok(stream) => {
                let client_id = *next_client_id;
                *next_client_id = next_client_id.saturating_add(1);

                if let Err(err) = stream.set_nonblocking(true) {
                    warn!(err = %err, "failed to set client stream nonblocking");
                    continue;
                }

                let should_quit = should_quit.clone();
                let server_event_tx = server_event_tx.clone();
                let spawned = crate::thread_spawn::spawn_named("liska-client-conn", move || {
                    if let Err(err) = client_transport::handle_client_handshake(
                        stream,
                        client_id,
                        &server_event_tx,
                        &should_quit,
                    ) {
                        debug!(client_id, err = %err, "client handshake failed");
                    }
                });
                if let Err(err) = spawned {
                    warn!(client_id, err = %err, "failed to spawn client connection thread; dropping connection");
                }
            }
            Err(ref err) if err.kind() == io::ErrorKind::WouldBlock => break,
            Err(err) => {
                error!(err = %err, "client listener accept failed");
                break;
            }
        }
    }

    Ok(())
}

/// Drains pending thin-client connections without starting handshakes.
///
/// During live handoff the old server must not let clients sit in the Unix
/// listener backlog waiting for a welcome frame that will never be sent.
pub(crate) fn reject_pending_client_connections(listener: &LocalListener) -> io::Result<()> {
    loop {
        match listener.accept() {
            Ok(_stream) => {}
            Err(ref err) if err.kind() == io::ErrorKind::WouldBlock => break,
            Err(err) => {
                error!(err = %err, "client listener reject failed");
                break;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn listener(name: &str) -> (LocalListener, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("liska-accept-wake-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("client.sock");
        let listener = crate::ipc::bind_local_listener(&path).unwrap();
        listener
            .set_nonblocking(interprocess::local_socket::ListenerNonblockingMode::Accept)
            .unwrap();
        (listener, path)
    }

    #[tokio::test]
    async fn wake_blocks_while_idle_and_fires_on_connect_without_a_timer() {
        let (listener, path) = listener("connect");
        let mut wake = ClientListenerWake::new();
        wake.ensure_registered(&listener);

        // Idle: no connection, so the wait must stay pending rather than spin.
        assert!(
            tokio::time::timeout(Duration::from_millis(100), wake.wait())
                .await
                .is_err(),
            "an idle listener must not wake the loop"
        );

        let _client = crate::ipc::connect_local_stream(&path).unwrap();
        tokio::time::timeout(Duration::from_secs(5), wake.wait())
            .await
            .expect("a connecting client wakes the loop");
        assert!(listener.accept().is_ok());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );

        // Drained: blocks again until the next client arrives.
        assert!(
            tokio::time::timeout(Duration::from_millis(100), wake.wait())
                .await
                .is_err()
        );
        let _second = crate::ipc::connect_local_stream(&path).unwrap();
        tokio::time::timeout(Duration::from_secs(5), wake.wait())
            .await
            .expect("each new client wakes the loop again");

        wake.reset();
        drop(listener);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[tokio::test]
    async fn unregistered_wake_never_fires() {
        let wake = ClientListenerWake::new();
        assert!(tokio::time::timeout(Duration::from_millis(50), wake.wait())
            .await
            .is_err());
    }
}
