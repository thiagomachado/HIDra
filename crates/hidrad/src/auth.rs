//! Peer credential lookup (`SO_PEERCRED` + `/proc/<pid>/stat`) and Polkit authorization.

#[cfg(target_os = "linux")]
use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;

use hidra_ipc::IpcError;

#[cfg(target_os = "linux")]
const POLKIT_DEST: &str = "org.freedesktop.PolicyKit1";
#[cfg(target_os = "linux")]
const POLKIT_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
#[cfg(target_os = "linux")]
const POLKIT_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";
#[cfg(target_os = "linux")]
const POLKIT_ALLOW_USER_INTERACTION: u32 = 0x1;

/// Credentials identifying the peer process connected over a local UNIX socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCredentials {
    pub pid: u32,
    pub uid: u32,
    pub start_time: u64,
}

/// Polkit actions enforced by `hidrad` before executing hardware operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolkitAction {
    Read,
    Configure,
}

impl PolkitAction {
    /// Returns the Polkit action ID string for this action.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "io.github.hidra.read",
            Self::Configure => "io.github.hidra.configure",
        }
    }
}

/// Errors returned during peer credential lookup or Polkit authorization.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("authorization denied for '{action}': {reason}")]
    Denied { action: String, reason: String },
    #[error("peer credential lookup failed: {0}")]
    PeerLookupFailed(String),
    #[error("authorization backend unavailable: {0}")]
    BackendUnavailable(String),
}

impl From<AuthError> for IpcError {
    fn from(err: AuthError) -> Self {
        match err {
            AuthError::Denied { action, reason } => Self::Unauthorized { action, reason },
            AuthError::PeerLookupFailed(reason) => {
                Self::Internal(format!("peer credential lookup failed: {reason}"))
            }
            AuthError::BackendUnavailable(reason) => {
                Self::Internal(format!("authorization backend unavailable: {reason}"))
            }
        }
    }
}

/// Authorizes a peer process to perform a [`PolkitAction`].
pub trait Authorizer: Send + Sync {
    fn authorize(&self, peer: &PeerCredentials, action: PolkitAction) -> Result<(), AuthError>;
}

/// Parses field 22 (`starttime`, in clock ticks since boot) from `/proc/<pid>/stat`.
pub fn parse_proc_stat_starttime(stat_contents: &str) -> Result<u64, AuthError> {
    let close_paren = stat_contents.rfind(')').ok_or_else(|| {
        AuthError::PeerLookupFailed(
            "malformed /proc/<pid>/stat: missing closing ')' after comm".to_string(),
        )
    })?;

    // Field 1 is `pid` and field 2 is `(comm)`, so the first token after the last `')'`
    // is field 3 (`state`, index 0), making field 22 (`starttime`) index 19.
    let starttime_field = stat_contents[close_paren + 1..]
        .split_ascii_whitespace()
        .nth(19)
        .ok_or_else(|| {
            AuthError::PeerLookupFailed(
                "malformed /proc/<pid>/stat: missing field 22 (starttime)".to_string(),
            )
        })?;

    starttime_field.parse::<u64>().map_err(|err| {
        AuthError::PeerLookupFailed(format!(
            "invalid starttime value '{starttime_field}' in /proc/<pid>/stat: {err}"
        ))
    })
}

/// Extracts `SO_PEERCRED` and `/proc/<pid>/stat` start time for a connected UNIX socket peer.
#[cfg(target_os = "linux")]
pub fn peer_credentials_from_stream(
    stream: &std::os::unix::net::UnixStream,
) -> Result<PeerCredentials, AuthError> {
    let fd = stream.as_raw_fd();
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;

    // SAFETY: `fd` is a valid open socket descriptor borrowed from `stream`, `cred` is
    // properly aligned and sized for `SO_PEERCRED`, and `len` is initialized to its size.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast::<libc::c_void>(),
            &raw mut len,
        )
    };
    if rc != 0 {
        return Err(AuthError::PeerLookupFailed(format!(
            "getsockopt(SO_PEERCRED) failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    if len as usize != std::mem::size_of::<libc::ucred>() {
        return Err(AuthError::PeerLookupFailed(format!(
            "getsockopt(SO_PEERCRED) returned unexpected length {len}"
        )));
    }
    let pid = u32::try_from(cred.pid)
        .ok()
        .filter(|&p| p > 0)
        .ok_or_else(|| {
            AuthError::PeerLookupFailed(format!("SO_PEERCRED returned invalid pid {}", cred.pid))
        })?;

    let stat_path = format!("/proc/{pid}/stat");
    let stat_contents = std::fs::read_to_string(&stat_path)
        .map_err(|err| AuthError::PeerLookupFailed(format!("failed to read {stat_path}: {err}")))?;
    let start_time = parse_proc_stat_starttime(&stat_contents)?;

    Ok(PeerCredentials {
        pid,
        uid: cred.uid,
        start_time,
    })
}

/// Polkit D-Bus authorizer querying `org.freedesktop.PolicyKit1.Authority`.
#[cfg(target_os = "linux")]
#[derive(Debug, Default, Clone, Copy)]
pub struct PolkitAuthorizer;

#[cfg(target_os = "linux")]
impl PolkitAuthorizer {
    /// Creates a new [`PolkitAuthorizer`].
    pub fn new() -> Self {
        Self
    }
}

#[cfg(target_os = "linux")]
impl Authorizer for PolkitAuthorizer {
    fn authorize(&self, peer: &PeerCredentials, action: PolkitAction) -> Result<(), AuthError> {
        let uid = i32::try_from(peer.uid).map_err(|_| {
            AuthError::PeerLookupFailed(format!("peer uid {} exceeds i32::MAX", peer.uid))
        })?;

        let conn = zbus::blocking::Connection::system().map_err(|err| {
            AuthError::BackendUnavailable(format!("failed to connect to system D-Bus: {err}"))
        })?;

        let mut subject_details: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
        subject_details.insert("pid", zbus::zvariant::Value::U32(peer.pid));
        subject_details.insert("start-time", zbus::zvariant::Value::U64(peer.start_time));
        subject_details.insert("uid", zbus::zvariant::Value::I32(uid));

        let details: HashMap<&str, &str> = HashMap::new();
        let reply = conn
            .call_method(
                Some(POLKIT_DEST),
                POLKIT_PATH,
                Some(POLKIT_IFACE),
                "CheckAuthorization",
                &(
                    ("unix-process", subject_details),
                    action.as_str(),
                    details,
                    POLKIT_ALLOW_USER_INTERACTION,
                    "",
                ),
            )
            .map_err(|err| {
                AuthError::BackendUnavailable(format!("Polkit CheckAuthorization failed: {err}"))
            })?;

        let (is_authorized, is_challenge, reply_details): (bool, bool, HashMap<String, String>) =
            reply.body().deserialize().map_err(|err| {
                AuthError::BackendUnavailable(format!(
                    "failed to decode Polkit CheckAuthorization reply: {err}"
                ))
            })?;

        if is_authorized {
            return Ok(());
        }

        let reason = if reply_details
            .get("polkit.dismissed")
            .is_some_and(|v| v == "true")
        {
            "authentication dialog was dismissed"
        } else if is_challenge {
            "authorization requires interactive authentication"
        } else {
            "denied by Polkit policy"
        };

        Err(AuthError::Denied {
            action: action.as_str().to_string(),
            reason: reason.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_polkit_action_ids() {
        assert_eq!(PolkitAction::Read.as_str(), "io.github.hidra.read");
        assert_eq!(
            PolkitAction::Configure.as_str(),
            "io.github.hidra.configure"
        );
    }

    #[test]
    fn test_parse_proc_stat_starttime_normal() {
        let stat = "1234 (hidra-cli) S 1 1234 1234 0 -1 4194304 100 0 0 0 10 5 0 0 20 0 1 0 123456789 5000000 1000";
        assert_eq!(parse_proc_stat_starttime(stat), Ok(123456789));
    }

    #[test]
    fn test_parse_proc_stat_starttime_with_spaces_and_parens_in_comm() {
        // After the last `')'`, field 3 (`S`) is index 0 and field 22 (`starttime`) is index 19.
        let stat =
            "4242 (hidra (v2) ui) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654321 21 22";
        assert_eq!(parse_proc_stat_starttime(stat), Ok(987654321));
    }

    #[test]
    fn test_parse_proc_stat_starttime_malformed_returns_error() {
        assert!(matches!(
            parse_proc_stat_starttime("1234 missing_parens S 1 2 3"),
            Err(AuthError::PeerLookupFailed(_))
        ));
        assert!(matches!(
            parse_proc_stat_starttime("1234 (short) S 1 2 3"),
            Err(AuthError::PeerLookupFailed(_))
        ));
        assert!(matches!(
            parse_proc_stat_starttime(
                "4242 (badnum) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 not_a_number 21 22"
            ),
            Err(AuthError::PeerLookupFailed(_))
        ));
    }

    #[test]
    fn test_auth_error_converts_to_ipc_error() {
        let denied = AuthError::Denied {
            action: PolkitAction::Configure.as_str().to_string(),
            reason: "denied by Polkit policy".to_string(),
        };
        assert_eq!(
            IpcError::from(denied),
            IpcError::Unauthorized {
                action: "io.github.hidra.configure".to_string(),
                reason: "denied by Polkit policy".to_string(),
            }
        );

        let lookup = AuthError::PeerLookupFailed("missing /proc entry".to_string());
        assert!(matches!(IpcError::from(lookup), IpcError::Internal(_)));

        let backend = AuthError::BackendUnavailable("dbus offline".to_string());
        assert!(matches!(IpcError::from(backend), IpcError::Internal(_)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_peer_credentials_from_local_unix_socket_pair() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().expect("create unix socket pair");
        let creds = peer_credentials_from_stream(&a).expect("read peer credentials");
        assert_eq!(creds.pid, std::process::id());
        // SAFETY: `getuid` has no preconditions and always succeeds.
        let expected_uid = unsafe { libc::getuid() };
        assert_eq!(creds.uid, expected_uid);
        assert!(creds.start_time > 0, "expected non-zero process start_time");
    }
}
