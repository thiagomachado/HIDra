//! IPC protocol, length-prefixed framing, and service abstraction for HIDra.

pub mod client;
pub mod commit;
pub mod protocol;
pub mod service;
#[cfg(any(test, feature = "test-util"))]
pub mod test_support;

#[cfg(unix)]
pub use client::{DEFAULT_SOCKET_TIMEOUT, UnixEventStream, UnixSocketClient};
pub use client::{resolve_service, resolve_service_with_env};
pub use commit::{CommitError, commit_device_changes};
pub use protocol::{
    ApplyChangesOutcome, DEFAULT_SOCKET_PATH, FrameError, IpcError, IpcEvent, IpcRequest,
    IpcResponse, MAX_FRAME_BYTES, OnboardSavedOutcome, PROTOCOL_VERSION, RequestPayload,
    ResponsePayload, RestoreSnapshotOutcome, read_frame, write_frame,
};
pub use service::{
    DiscoverOutcome, HidraService, LocalHidraService, LocalHidraServiceRef, PongInfo,
};
