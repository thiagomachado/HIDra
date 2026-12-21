//! Blocking UNIX domain socket accept loop with idle timeout and per-connection I/O timeouts.

use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

use hidra_ipc::{IpcRequest, read_frame, write_frame};

use crate::auth::Authorizer;
#[cfg(target_os = "linux")]
use crate::auth::peer_credentials_from_stream;
use crate::handler::DaemonHandler;

/// Default per-connection read/write timeout enforced by the daemon.
pub const DEFAULT_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// Default idle timeout used when `hidrad` is started via systemd socket activation.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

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

/// Runs the `hidrad` accept loop on `listener`, dispatching each request to `handler`.
///
/// The listener is placed in non-blocking mode so `config.idle_timeout` is enforced promptly
/// between connections. Non-fatal per-client I/O or framing errors are logged to `stderr`
/// without terminating the daemon.
#[cfg(target_os = "linux")]
pub fn run_server<A: Authorizer>(
    listener: UnixListener,
    handler: &DaemonHandler<A>,
    config: ServerConfig,
) -> std::io::Result<()> {
    listener.set_nonblocking(true)?;
    let mut last_activity = Instant::now();

    loop {
        match listener.accept() {
            Ok((stream, _addr)) => {
                handle_connection(stream, handler, config.io_timeout);
                last_activity = Instant::now();
            }
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                if let Some(idle_timeout) = config.idle_timeout {
                    let elapsed = last_activity.elapsed();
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

    let response = handler.handle_request(&peer, request);
    if let Err(err) = write_frame(&mut stream, &response) {
        eprintln!(
            "hidrad: failed to write response frame to pid {}: {err}",
            peer.pid
        );
    }
}
