#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use hidra_core::{
    ButtonListReport, CapturedDeviceSnapshot, ConfigChange, DeviceConfigFile, DeviceEvent,
    DeviceInspection, DeviceSnapshot, DpiStageConfig,
};

use crate::protocol::IpcError;
#[cfg(unix)]
use crate::protocol::{
    ApplyChangesOutcome, DEFAULT_SOCKET_PATH, FrameError, IpcEvent, IpcRequest, IpcResponse,
    OnboardSavedOutcome, PROTOCOL_VERSION, RequestPayload, ResponsePayload, RestoreSnapshotOutcome,
    read_frame, write_frame,
};
#[cfg(unix)]
use crate::service::{DiscoverOutcome, PongInfo};
use crate::service::{HidraService, LocalHidraService};

/// Default read/write timeout applied to each UNIX socket IPC request.
#[cfg(unix)]
pub const DEFAULT_SOCKET_TIMEOUT: Duration = Duration::from_secs(30);

/// Blocking UNIX domain socket client that talks to `hidrad` using length-prefixed JSON frames.
#[cfg(unix)]
#[derive(Debug, Clone)]
pub struct UnixSocketClient {
    socket_path: PathBuf,
    timeout: Duration,
}

#[cfg(unix)]
impl UnixSocketClient {
    /// Creates a client targeting `socket_path` with [`DEFAULT_SOCKET_TIMEOUT`].
    pub fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            timeout: DEFAULT_SOCKET_TIMEOUT,
        }
    }

    /// Creates a client targeting [`DEFAULT_SOCKET_PATH`].
    pub fn default_path() -> Self {
        Self::new(PathBuf::from(DEFAULT_SOCKET_PATH))
    }

    /// Overrides the per-request read/write timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns the configured UNIX socket path.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Subscribes to unsolicited device events pushed by `hidrad`.
    pub fn subscribe_events(&self, target: &str) -> Result<UnixEventStream, IpcError> {
        let mut stream =
            UnixStream::connect(&self.socket_path).map_err(|err| IpcError::ConnectionFailed {
                socket_path: self.socket_path.display().to_string(),
                message: err.to_string(),
            })?;

        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(|err| IpcError::Transport(err.to_string()))?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(|err| IpcError::Transport(err.to_string()))?;

        let request = IpcRequest {
            protocol_version: PROTOCOL_VERSION,
            payload: RequestPayload::SubscribeEvents {
                target: target.to_string(),
            },
        };
        write_frame(&mut stream, &request).map_err(map_frame_error)?;
        let response: IpcResponse = read_frame(&mut stream).map_err(map_frame_error)?;

        if let Err(err @ IpcError::IncompatibleProtocol { .. }) = response.result {
            return Err(err);
        }
        if response.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::IncompatibleProtocol {
                server_version: response.protocol_version,
                client_version: PROTOCOL_VERSION,
            });
        }

        let device_id = match response.result? {
            ResponsePayload::Subscribed { device_id } => device_id,
            other => {
                return Err(IpcError::Protocol(format!(
                    "unexpected response payload for SubscribeEvents: {other:?}"
                )));
            }
        };

        // Block indefinitely on event frames so idle subscriptions consume no CPU.
        stream
            .set_read_timeout(None)
            .map_err(|err| IpcError::Transport(err.to_string()))?;

        Ok(UnixEventStream { device_id, stream })
    }

    fn send_request(&self, payload: RequestPayload) -> Result<ResponsePayload, IpcError> {
        let mut stream =
            UnixStream::connect(&self.socket_path).map_err(|err| IpcError::ConnectionFailed {
                socket_path: self.socket_path.display().to_string(),
                message: err.to_string(),
            })?;

        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(|err| IpcError::Transport(err.to_string()))?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(|err| IpcError::Transport(err.to_string()))?;

        let request = IpcRequest {
            protocol_version: PROTOCOL_VERSION,
            payload,
        };
        write_frame(&mut stream, &request).map_err(map_frame_error)?;
        let response: IpcResponse = read_frame(&mut stream).map_err(map_frame_error)?;

        if let Err(err @ IpcError::IncompatibleProtocol { .. }) = response.result {
            return Err(err);
        }
        if response.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::IncompatibleProtocol {
                server_version: response.protocol_version,
                client_version: PROTOCOL_VERSION,
            });
        }

        response.result
    }
}

/// Active read-only event stream connected to `hidrad`.
#[cfg(unix)]
pub struct UnixEventStream {
    device_id: String,
    stream: UnixStream,
}

#[cfg(unix)]
impl UnixEventStream {
    /// Returns the resolved device ID for this subscription.
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// Blocks until the next pushed [`DeviceEvent`] arrives or the connection closes.
    pub fn read_event(&mut self) -> Result<DeviceEvent, IpcError> {
        self.stream
            .set_read_timeout(None)
            .map_err(|err| IpcError::Transport(err.to_string()))?;
        let envelope: IpcEvent = read_frame(&mut self.stream).map_err(map_frame_error)?;
        if envelope.protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::IncompatibleProtocol {
                server_version: envelope.protocol_version,
                client_version: PROTOCOL_VERSION,
            });
        }
        Ok(envelope.event)
    }

    /// Waits up to `timeout` for the next pushed [`DeviceEvent`].
    /// Returns `Ok(None)` when the timeout elapses without incoming data.
    pub fn read_event_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<DeviceEvent>, IpcError> {
        self.stream
            .set_read_timeout(Some(timeout))
            .map_err(|err| IpcError::Transport(err.to_string()))?;
        match read_frame::<_, IpcEvent>(&mut self.stream) {
            Ok(envelope) => {
                if envelope.protocol_version != PROTOCOL_VERSION {
                    return Err(IpcError::IncompatibleProtocol {
                        server_version: envelope.protocol_version,
                        client_version: PROTOCOL_VERSION,
                    });
                }
                Ok(Some(envelope.event))
            }
            Err(FrameError::Io(ref err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(err) => Err(map_frame_error(err)),
        }
    }
}

#[cfg(unix)]
fn map_frame_error(err: FrameError) -> IpcError {
    match err {
        FrameError::Io(io_err) => IpcError::Transport(io_err.to_string()),
        FrameError::EmptyFrame | FrameError::TooLarge { .. } | FrameError::Json(_) => {
            IpcError::Protocol(err.to_string())
        }
    }
}

#[cfg(unix)]
impl HidraService for UnixSocketClient {
    fn ping(&self) -> Result<PongInfo, IpcError> {
        match self.send_request(RequestPayload::Ping)? {
            ResponsePayload::Pong {
                daemon_version,
                protocol_version,
            } => Ok(PongInfo {
                daemon_version,
                protocol_version,
            }),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for Ping: {other:?}"
            ))),
        }
    }

    fn discover(
        &self,
        device_config: Option<DeviceConfigFile>,
    ) -> Result<DiscoverOutcome, IpcError> {
        match self.send_request(RequestPayload::Discover { device_config })? {
            ResponsePayload::Discover {
                result,
                updated_config,
            } => Ok(DiscoverOutcome {
                result,
                updated_config,
            }),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for Discover: {other:?}"
            ))),
        }
    }

    fn inspect(&self, target: &str) -> Result<DeviceInspection, IpcError> {
        match self.send_request(RequestPayload::Inspect {
            target: target.to_string(),
        })? {
            ResponsePayload::Inspect(inspection) => Ok(inspection),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for Inspect: {other:?}"
            ))),
        }
    }

    fn list_buttons(&self, target: &str) -> Result<ButtonListReport, IpcError> {
        match self.send_request(RequestPayload::ListButtons {
            target: target.to_string(),
        })? {
            ResponsePayload::ListButtons(report) => Ok(report),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for ListButtons: {other:?}"
            ))),
        }
    }

    fn capture_snapshot(
        &self,
        target: &str,
        validate_changes: Option<&[ConfigChange]>,
    ) -> Result<CapturedDeviceSnapshot, IpcError> {
        match self.send_request(RequestPayload::CaptureSnapshot {
            target: target.to_string(),
            validate_changes: validate_changes.map(ToOwned::to_owned),
        })? {
            ResponsePayload::CaptureSnapshot {
                device_id,
                snapshot,
            } => Ok(CapturedDeviceSnapshot {
                device_id,
                snapshot,
            }),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for CaptureSnapshot: {other:?}"
            ))),
        }
    }

    fn apply_changes(
        &self,
        target: &str,
        changes: &[ConfigChange],
    ) -> Result<ApplyChangesOutcome, IpcError> {
        match self.send_request(RequestPayload::ApplyChanges {
            target: target.to_string(),
            changes: changes.to_vec(),
        })? {
            ResponsePayload::ApplyChanges(outcome) => Ok(outcome),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for ApplyChanges: {other:?}"
            ))),
        }
    }

    fn restore_snapshot(
        &self,
        target: &str,
        snapshot: &DeviceSnapshot,
    ) -> Result<RestoreSnapshotOutcome, IpcError> {
        match self.send_request(RequestPayload::RestoreSnapshot {
            target: target.to_string(),
            snapshot: snapshot.clone(),
        })? {
            ResponsePayload::RestoreSnapshot(outcome) => Ok(outcome),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for RestoreSnapshot: {other:?}"
            ))),
        }
    }

    fn save_to_onboard(
        &self,
        target: &str,
        slot: Option<u8>,
        dpi_stages: Option<&DpiStageConfig>,
    ) -> Result<OnboardSavedOutcome, IpcError> {
        match self.send_request(RequestPayload::SaveToOnboard {
            target: target.to_string(),
            slot,
            dpi_stages: dpi_stages.cloned(),
        })? {
            ResponsePayload::OnboardSaved(outcome) => Ok(outcome),
            other => Err(IpcError::Protocol(format!(
                "unexpected response payload for SaveToOnboard: {other:?}"
            ))),
        }
    }
}

fn is_direct_env_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
}

/// Resolves the active [`HidraService`] implementation using process environment variables.
///
/// Selects [`LocalHidraService`] when `direct_flag` is `true`, `HIDRA_DIRECT` is set to a truthy
/// value (`1`, `true`, `yes`), or the target platform is not Linux. Otherwise selects
/// [`UnixSocketClient`] pointing to `HIDRA_SOCKET` (when set and non-empty) or
/// [`DEFAULT_SOCKET_PATH`].
pub fn resolve_service(direct_flag: bool) -> Result<Box<dyn HidraService + Send + Sync>, IpcError> {
    let hidra_direct = std::env::var("HIDRA_DIRECT").ok();
    let hidra_socket = std::env::var("HIDRA_SOCKET").ok();
    resolve_service_with_env(
        direct_flag,
        hidra_direct.as_deref(),
        hidra_socket.as_deref(),
    )
}

/// Pure, testable variant of [`resolve_service`] taking explicit environment values.
pub fn resolve_service_with_env(
    direct_flag: bool,
    hidra_direct: Option<&str>,
    hidra_socket: Option<&str>,
) -> Result<Box<dyn HidraService + Send + Sync>, IpcError> {
    if direct_flag || is_direct_env_enabled(hidra_direct) || !cfg!(target_os = "linux") {
        return Ok(Box::new(LocalHidraService::new()));
    }

    #[cfg(unix)]
    {
        let socket_path = hidra_socket
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SOCKET_PATH));
        Ok(Box::new(UnixSocketClient::new(socket_path)))
    }

    #[cfg(not(unix))]
    {
        let _ = hidra_socket;
        Ok(Box::new(LocalHidraService::new()))
    }
}
