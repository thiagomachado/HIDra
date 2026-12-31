//! Request dispatch, protocol validation, authorization checks, and serialized hardware access.

use std::sync::Mutex;

use hidra_core::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use hidra_core::vendor::{EventSubscription, VendorRegistry};
use hidra_core::{
    MemoryBackupStore, MemoryDeviceConfigStore, capture_device_snapshot_with,
    discover_devices_with_config, inspect_device_with, list_device_buttons_with,
    open_device_event_stream_with, restore_device_snapshot_with, run_device_changes_with,
    save_device_onboard_profile_with,
};
use hidra_ipc::{
    ApplyChangesOutcome, IpcError, IpcRequest, IpcResponse, OnboardSavedOutcome, PROTOCOL_VERSION,
    RequestPayload, ResponsePayload, RestoreSnapshotOutcome,
};

use crate::auth::{Authorizer, PeerCredentials, PolkitAction};

/// Maps an IPC [`RequestPayload`] to the [`PolkitAction`] required to execute it.
///
/// `Ping` requires no authorization (`None`) so clients can always probe daemon liveness.
pub fn required_action(payload: &RequestPayload) -> Option<PolkitAction> {
    match payload {
        RequestPayload::Ping => None,
        RequestPayload::Discover { .. }
        | RequestPayload::Inspect { .. }
        | RequestPayload::ListButtons { .. }
        | RequestPayload::CaptureSnapshot { .. }
        | RequestPayload::SubscribeEvents { .. } => Some(PolkitAction::Read),
        RequestPayload::ApplyChanges { .. }
        | RequestPayload::RestoreSnapshot { .. }
        | RequestPayload::SaveToOnboard { .. } => Some(PolkitAction::Configure),
    }
}

enum HardwareBackend {
    Platform,
    Custom {
        hid: Box<dyn HidBackend + Send + Sync>,
        non_hid: Box<dyn NonHidBackend + Send + Sync>,
    },
}

struct HardwareState {
    backend: HardwareBackend,
    registry: VendorRegistry,
}

impl HardwareState {
    fn with_backends<T>(
        &self,
        f: impl FnOnce(&dyn HidBackend, &dyn NonHidBackend, &VendorRegistry) -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        match &self.backend {
            HardwareBackend::Platform => {
                let hid_backend = HidapiBackend::new()?;
                let non_hid_backend = default_non_hid_backend();
                f(&hid_backend, non_hid_backend.as_ref(), &self.registry)
            }
            HardwareBackend::Custom { hid, non_hid } => {
                f(hid.as_ref(), non_hid.as_ref(), &self.registry)
            }
        }
    }
}

/// Stateless IPC request handler that enforces Polkit authorization and serializes hardware I/O.
pub struct DaemonHandler<A: Authorizer> {
    authorizer: A,
    hardware: Mutex<HardwareState>,
}

impl<A: Authorizer> DaemonHandler<A> {
    /// Creates a production handler using platform HID/sysfs backends and default vendor drivers.
    pub fn new(authorizer: A) -> Self {
        Self {
            authorizer,
            hardware: Mutex::new(HardwareState {
                backend: HardwareBackend::Platform,
                registry: VendorRegistry::default(),
            }),
        }
    }

    /// Creates a handler with caller-supplied `Send + Sync` backends and default vendor drivers.
    pub fn with_backends(
        authorizer: A,
        hid_backend: Box<dyn HidBackend + Send + Sync>,
        non_hid_backend: Box<dyn NonHidBackend + Send + Sync>,
    ) -> Self {
        Self::with_backends_and_registry(
            authorizer,
            hid_backend,
            non_hid_backend,
            VendorRegistry::default(),
        )
    }

    /// Creates a handler with caller-supplied backends and a custom [`VendorRegistry`].
    pub fn with_backends_and_registry(
        authorizer: A,
        hid_backend: Box<dyn HidBackend + Send + Sync>,
        non_hid_backend: Box<dyn NonHidBackend + Send + Sync>,
        registry: VendorRegistry,
    ) -> Self {
        Self {
            authorizer,
            hardware: Mutex::new(HardwareState {
                backend: HardwareBackend::Custom {
                    hid: hid_backend,
                    non_hid: non_hid_backend,
                },
                registry,
            }),
        }
    }

    /// Validates, authorizes, and executes a single [`IpcRequest`].
    pub fn handle_request(&self, peer: &PeerCredentials, request: IpcRequest) -> IpcResponse {
        if request.protocol_version != PROTOCOL_VERSION {
            return IpcResponse {
                protocol_version: PROTOCOL_VERSION,
                result: Err(IpcError::IncompatibleProtocol {
                    server_version: PROTOCOL_VERSION,
                    client_version: request.protocol_version,
                }),
            };
        }

        if let Some(action) = required_action(&request.payload)
            && let Err(err) = self.authorizer.authorize(peer, action)
        {
            return IpcResponse {
                protocol_version: PROTOCOL_VERSION,
                result: Err(IpcError::from(err)),
            };
        }

        let result = self.execute_payload(request.payload);
        IpcResponse {
            protocol_version: PROTOCOL_VERSION,
            result,
        }
    }

    fn execute_payload(&self, payload: RequestPayload) -> Result<ResponsePayload, IpcError> {
        if matches!(payload, RequestPayload::Ping) {
            return Ok(ResponsePayload::Pong {
                daemon_version: env!("CARGO_PKG_VERSION").to_string(),
                protocol_version: PROTOCOL_VERSION,
            });
        }

        let hardware = self
            .hardware
            .lock()
            .map_err(|_| IpcError::Internal("hardware lock poisoned".to_string()))?;

        hardware.with_backends(|hid, non_hid, registry| match payload {
            RequestPayload::Ping => unreachable!("handled before locking hardware"),
            RequestPayload::Discover { device_config } => {
                let config_store = MemoryDeviceConfigStore::new(device_config);
                let result = discover_devices_with_config(hid, non_hid, registry, &config_store)?;
                Ok(ResponsePayload::Discover {
                    result,
                    updated_config: config_store.into_updated(),
                })
            }
            RequestPayload::Inspect { target } => {
                let inspection = inspect_device_with(&target, hid, non_hid, registry)?;
                Ok(ResponsePayload::Inspect(inspection))
            }
            RequestPayload::ListButtons { target } => {
                let report = list_device_buttons_with(&target, hid, non_hid, registry)?;
                Ok(ResponsePayload::ListButtons(report))
            }
            RequestPayload::CaptureSnapshot {
                target,
                validate_changes,
            } => {
                let captured = capture_device_snapshot_with(
                    &target,
                    validate_changes.as_deref(),
                    hid,
                    non_hid,
                    registry,
                )?;
                Ok(ResponsePayload::CaptureSnapshot {
                    device_id: captured.device_id,
                    snapshot: captured.snapshot,
                })
            }
            RequestPayload::ApplyChanges { target, changes } => {
                let backup_store = MemoryBackupStore::new();
                let report = run_device_changes_with(
                    &target,
                    &changes,
                    hid,
                    non_hid,
                    registry,
                    &backup_store,
                )?;
                Ok(ResponsePayload::ApplyChanges(ApplyChangesOutcome {
                    device_id: report.device_id,
                    applied_changes: report.applied_changes,
                    notes: report.notes,
                }))
            }
            RequestPayload::RestoreSnapshot { target, snapshot } => {
                let result =
                    restore_device_snapshot_with(&target, &snapshot, hid, non_hid, registry)?;
                Ok(ResponsePayload::RestoreSnapshot(RestoreSnapshotOutcome {
                    device_id: result.device_id,
                    notes: result.notes,
                }))
            }
            RequestPayload::SaveToOnboard {
                target,
                slot,
                dpi_stages,
            } => {
                let backup_store = MemoryBackupStore::new();
                let report = save_device_onboard_profile_with(
                    &target,
                    slot,
                    dpi_stages.as_ref(),
                    hid,
                    non_hid,
                    registry,
                    &backup_store,
                )?;
                Ok(ResponsePayload::OnboardSaved(OnboardSavedOutcome {
                    device_id: report.device_id,
                    slot: report.slot,
                    notes: report.notes,
                }))
            }
            RequestPayload::SubscribeEvents { .. } => Err(IpcError::Internal(
                "SubscribeEvents must be handled in streaming mode".to_string(),
            )),
        })
    }

    /// Validates, authorizes, and opens a standalone event stream without holding the
    /// hardware mutex across subsequent event reads.
    pub fn open_event_stream(
        &self,
        peer: &PeerCredentials,
        request: IpcRequest,
    ) -> Result<EventSubscription, Box<IpcResponse>> {
        let err_response = |err: IpcError| {
            Box::new(IpcResponse {
                protocol_version: PROTOCOL_VERSION,
                result: Err(err),
            })
        };
        if request.protocol_version != PROTOCOL_VERSION {
            return Err(err_response(IpcError::IncompatibleProtocol {
                server_version: PROTOCOL_VERSION,
                client_version: request.protocol_version,
            }));
        }
        let target = match &request.payload {
            RequestPayload::SubscribeEvents { target } => target.clone(),
            _ => {
                return Err(err_response(IpcError::Internal(
                    "expected SubscribeEvents payload".to_string(),
                )));
            }
        };
        if let Err(err) = self.authorizer.authorize(peer, PolkitAction::Read) {
            return Err(err_response(err.into()));
        }
        let state = self
            .hardware
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .with_backends(|hid, non_hid, registry| {
                Ok(open_device_event_stream_with(
                    &target, hid, non_hid, registry,
                )?)
            })
            .map_err(err_response)
    }
}

#[cfg(test)]
mod tests {
    use hidra_core::{DeviceSnapshot, StructuredSnapshot};

    use super::*;

    #[test]
    fn test_required_action_mapping() {
        assert_eq!(required_action(&RequestPayload::Ping), None);
        assert_eq!(
            required_action(&RequestPayload::Discover {
                device_config: None
            }),
            Some(PolkitAction::Read)
        );
        assert_eq!(
            required_action(&RequestPayload::Inspect {
                target: "dev".to_string()
            }),
            Some(PolkitAction::Read)
        );
        assert_eq!(
            required_action(&RequestPayload::ListButtons {
                target: "dev".to_string()
            }),
            Some(PolkitAction::Read)
        );
        assert_eq!(
            required_action(&RequestPayload::CaptureSnapshot {
                target: "dev".to_string(),
                validate_changes: None
            }),
            Some(PolkitAction::Read)
        );
        assert_eq!(
            required_action(&RequestPayload::ApplyChanges {
                target: "dev".to_string(),
                changes: Vec::new()
            }),
            Some(PolkitAction::Configure)
        );
        assert_eq!(
            required_action(&RequestPayload::RestoreSnapshot {
                target: "dev".to_string(),
                snapshot: DeviceSnapshot {
                    schema_version: 1,
                    device_id: "dev".to_string(),
                    vendor_id: 0x046d,
                    product_id: 0xc547,
                    manufacturer: "Logitech".to_string(),
                    model: "Mouse".to_string(),
                    captured_at: "2026-01-01T00:00:00.000Z".to_string(),
                    structured: StructuredSnapshot::default(),
                    vendor_blob: None,
                }
            }),
            Some(PolkitAction::Configure)
        );
        assert_eq!(
            required_action(&RequestPayload::SaveToOnboard {
                target: "dev".to_string(),
                slot: None,
                dpi_stages: None,
            }),
            Some(PolkitAction::Configure)
        );
    }
}
