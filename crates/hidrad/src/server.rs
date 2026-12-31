//! UNIX domain socket accept loop with bounded per-connection worker threads,
//! idle timeout, and per-connection I/O timeouts.

#[cfg(target_os = "linux")]
use std::io::{ErrorKind, Read};
#[cfg(target_os = "linux")]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(target_os = "linux")]
use std::sync::Mutex;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

#[cfg(target_os = "linux")]
use hidra_ipc::{
    IpcEvent, IpcRequest, IpcResponse, PROTOCOL_VERSION, RequestPayload, ResponsePayload,
    read_frame, write_frame,
};

#[cfg(target_os = "linux")]
use crate::auth::{Authorizer, peer_credentials_from_stream};
#[cfg(target_os = "linux")]
use crate::handler::DaemonHandler;

/// Default per-connection read/write timeout enforced by the daemon.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Default idle timeout used when `hidrad` is started via systemd socket activation.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Maximum number of client connections handled concurrently.
pub const MAX_CONCURRENT_CONNECTIONS: usize = 16;

#[cfg(target_os = "linux")]
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Runtime timeout configuration for [`run_server`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerConfig {
    /// Optional inactivity timeout after which the accept loop exits cleanly.
    pub idle_timeout: Option<Duration>,
    /// Per-connection read/write timeout applied to each accepted client stream.
    pub io_timeout: Duration,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            idle_timeout: None,
            io_timeout: DEFAULT_IO_TIMEOUT,
        }
    }
}

#[cfg(target_os = "linux")]
struct ConnectionGuard<'a> {
    active_connections: &'a AtomicUsize,
    last_activity: &'a Mutex<Instant>,
}

#[cfg(target_os = "linux")]
impl<'a> ConnectionGuard<'a> {
    fn new(active_connections: &'a AtomicUsize, last_activity: &'a Mutex<Instant>) -> Self {
        Self {
            active_connections,
            last_activity,
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for ConnectionGuard<'_> {
    fn drop(&mut self) {
        *self
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();
        self.active_connections.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(target_os = "linux")]
fn try_acquire_connection_slot(active_connections: &AtomicUsize) -> bool {
    let mut current = active_connections.load(Ordering::Acquire);
    while current < MAX_CONCURRENT_CONNECTIONS {
        match active_connections.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
    false
}

/// Runs the `hidrad` accept loop on `listener`, dispatching each client connection to a
/// bounded worker thread backed by `handler`.
///
/// The listener is placed in non-blocking mode so `config.idle_timeout` is enforced promptly
/// when no connections are active. Non-fatal per-client I/O or framing errors are logged to
/// `stderr` without terminating the daemon.
#[cfg(target_os = "linux")]
pub fn run_server<A: Authorizer>(
    listener: UnixListener,
    handler: &DaemonHandler<A>,
    config: ServerConfig,
) -> std::io::Result<()> {
    listener.set_nonblocking(true)?;
    let active_connections = AtomicUsize::new(0);
    let last_activity = Mutex::new(Instant::now());

    std::thread::scope(|scope| {
        loop {
            match listener.accept() {
                Ok((stream, _addr)) => {
                    if !try_acquire_connection_slot(&active_connections) {
                        eprintln!(
                            "hidrad: rejecting client connection: max concurrent connections ({MAX_CONCURRENT_CONNECTIONS}) reached"
                        );
                        drop(stream);
                        continue;
                    }

                    *last_activity
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Instant::now();

                    let guard = ConnectionGuard::new(&active_connections, &last_activity);
                    let io_timeout = config.io_timeout;
                    if let Err(err) = std::thread::Builder::new()
                        .name("hidrad-conn".to_string())
                        .spawn_scoped(scope, move || {
                            let _guard = guard;
                            handle_connection(stream, handler, io_timeout);
                        })
                    {
                        eprintln!("hidrad: failed to spawn connection worker thread: {err}");
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    if let Some(idle_timeout) = config.idle_timeout
                        && active_connections.load(Ordering::Acquire) == 0
                    {
                        let elapsed = last_activity
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .elapsed();
                        if elapsed >= idle_timeout {
                            return Ok(());
                        }
                        let remaining = idle_timeout.saturating_sub(elapsed);
                        std::thread::sleep(POLL_INTERVAL.min(remaining));
                    } else {
                        std::thread::sleep(POLL_INTERVAL);
                    }
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) if err.kind() == ErrorKind::ConnectionAborted => {
                    eprintln!("hidrad: client connection aborted before accept completed: {err}");
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
    })
}

#[cfg(target_os = "linux")]
fn handle_connection<A: Authorizer>(
    mut stream: UnixStream,
    handler: &DaemonHandler<A>,
    io_timeout: Duration,
) {
    if let Err(err) = stream.set_nonblocking(false) {
        eprintln!("hidrad: failed to set client stream blocking mode: {err}");
        return;
    }
    if let Err(err) = stream.set_read_timeout(Some(io_timeout)) {
        eprintln!("hidrad: failed to set client read timeout: {err}");
        return;
    }
    if let Err(err) = stream.set_write_timeout(Some(io_timeout)) {
        eprintln!("hidrad: failed to set client write timeout: {err}");
        return;
    }

    let peer = match peer_credentials_from_stream(&stream) {
        Ok(peer) => peer,
        Err(err) => {
            eprintln!("hidrad: failed to identify client peer credentials: {err}");
            return;
        }
    };

    let request: IpcRequest = match read_frame(&mut stream) {
        Ok(request) => request,
        Err(err) => {
            eprintln!(
                "hidrad: failed to read request frame from pid {}: {err}",
                peer.pid
            );
            return;
        }
    };

    if matches!(request.payload, RequestPayload::SubscribeEvents { .. }) {
        handle_event_subscription(&mut stream, handler, &peer, request);
        return;
    }

    let response = handler.handle_request(&peer, request);
    if let Err(err) = write_frame(&mut stream, &response) {
        eprintln!(
            "hidrad: failed to write response frame to pid {}: {err}",
            peer.pid
        );
    }
}

#[cfg(target_os = "linux")]
const EVENT_POLL_TIMEOUT_MS: i32 = 500;

#[cfg(target_os = "linux")]
fn is_peer_disconnected(stream: &mut UnixStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0u8; 1];
    let disconnected = match stream.read(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(err) if err.kind() == ErrorKind::WouldBlock => false,
        Err(err) if err.kind() == ErrorKind::Interrupted => false,
        Err(_) => true,
    };
    let _ = stream.set_nonblocking(false);
    disconnected
}

#[cfg(target_os = "linux")]
fn handle_event_subscription<A: Authorizer>(
    stream: &mut UnixStream,
    handler: &DaemonHandler<A>,
    peer: &crate::auth::PeerCredentials,
    request: IpcRequest,
) {
    let mut subscription = match handler.open_event_stream(peer, request) {
        Ok(sub) => sub,
        Err(response) => {
            if let Err(err) = write_frame(stream, response.as_ref()) {
                eprintln!(
                    "hidrad: failed to write SubscribeEvents error frame to pid {}: {err}",
                    peer.pid
                );
            }
            return;
        }
    };

    let ack = IpcResponse {
        protocol_version: PROTOCOL_VERSION,
        result: Ok(ResponsePayload::Subscribed {
            device_id: subscription.device_id.clone(),
        }),
    };
    if let Err(err) = write_frame(stream, &ack) {
        eprintln!(
            "hidrad: failed to write Subscribed ack frame to pid {}: {err}",
            peer.pid
        );
        return;
    }

    loop {
        if is_peer_disconnected(stream) {
            break;
        }
        match subscription.stream.next_event(EVENT_POLL_TIMEOUT_MS) {
            Ok(Some(event)) => {
                let envelope = IpcEvent {
                    protocol_version: PROTOCOL_VERSION,
                    event,
                };
                if write_frame(stream, &envelope).is_err() {
                    break;
                }
            }
            Ok(None) => continue,
            Err(err) => {
                eprintln!(
                    "hidrad: event stream ended for '{}' (pid {}): {err}",
                    subscription.device_id, peer.pid
                );
                break;
            }
        }
    }
}
