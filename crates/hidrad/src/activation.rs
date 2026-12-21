//! Systemd socket activation (`LISTEN_PID` / `LISTEN_FDS`) and manual UNIX socket binding.

#[cfg(target_os = "linux")]
use std::os::fd::FromRawFd;
#[cfg(target_os = "linux")]
use std::os::unix::fs::FileTypeExt;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
use hidra_ipc::DEFAULT_SOCKET_PATH;

#[cfg(target_os = "linux")]
const SD_LISTEN_FDS_START: std::os::fd::RawFd = 3;

/// Source of the listening UNIX domain socket used by `hidrad`.
#[cfg(unix)]
pub enum ListenerSource {
    /// Inherited from systemd socket activation (`fd 3`).
    SystemdActivated(UnixListener),
    /// Bound directly to a filesystem path by `hidrad`.
    BoundPath {
        listener: UnixListener,
        path: PathBuf,
    },
}

#[cfg(unix)]
impl ListenerSource {
    /// Returns `true` if the listener was inherited via systemd socket activation.
    pub fn is_systemd_activated(&self) -> bool {
        matches!(self, Self::SystemdActivated(_))
    }

    /// Consumes this wrapper and returns the underlying [`UnixListener`].
    pub fn into_listener(self) -> UnixListener {
        match self {
            Self::SystemdActivated(listener) | Self::BoundPath { listener, .. } => listener,
        }
    }
}

/// Parses systemd socket activation variables and returns the number of passed descriptors
/// when `LISTEN_PID` matches `current_pid` and `LISTEN_FDS >= 1`.
pub fn parse_systemd_listen_fds(
    listen_pid: Option<&str>,
    listen_fds: Option<&str>,
    current_pid: u32,
) -> Option<usize> {
    let pid = listen_pid?.trim().parse::<u32>().ok()?;
    if pid != current_pid {
        return None;
    }
    let fds = listen_fds?.trim().parse::<usize>().ok()?;
    (fds >= 1).then_some(fds)
}

#[cfg(target_os = "linux")]
fn set_cloexec(fd: std::os::fd::RawFd) -> std::io::Result<()> {
    // SAFETY: `fcntl(F_GETFD)` only reads descriptor flags on an inherited listening fd.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fcntl(F_SETFD)` sets `FD_CLOEXEC` on the same valid descriptor.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
    if rc < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Resolves the listening UNIX socket either from systemd socket activation (`fd 3`)
/// or by binding `socket_path` (or [`DEFAULT_SOCKET_PATH`] when `None`).
///
/// Must be called during single-threaded daemon startup before spawning threads,
/// because adopting systemd activation clears `LISTEN_PID` and `LISTEN_FDS` from the environment.
#[cfg(target_os = "linux")]
pub fn resolve_listener(socket_path: Option<&Path>) -> std::io::Result<ListenerSource> {
    let listen_pid = std::env::var("LISTEN_PID").ok();
    let listen_fds = std::env::var("LISTEN_FDS").ok();

    if parse_systemd_listen_fds(
        listen_pid.as_deref(),
        listen_fds.as_deref(),
        std::process::id(),
    )
    .is_some()
    {
        // SAFETY: Called during single-threaded startup before spawning worker threads,
        // preventing child processes from inheriting systemd activation variables.
        unsafe {
            std::env::remove_var("LISTEN_PID");
            std::env::remove_var("LISTEN_FDS");
            std::env::remove_var("LISTEN_FDNAMES");
        }

        set_cloexec(SD_LISTEN_FDS_START)?;

        // SAFETY: Systemd passed descriptor 3 (`SD_LISTEN_FDS_START`) as an open listening
        // UNIX socket owned exclusively by this process once `LISTEN_PID`/`LISTEN_FDS` match.
        let listener = unsafe { UnixListener::from_raw_fd(SD_LISTEN_FDS_START) };
        return Ok(ListenerSource::SystemdActivated(listener));
    }

    let path = socket_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SOCKET_PATH));

    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    match std::fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if !metadata.file_type().is_socket() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("refusing to remove non-socket path at {}", path.display()),
                ));
            }
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    let listener = UnixListener::bind(&path)?;
    Ok(ListenerSource::BoundPath { listener, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_systemd_listen_fds_valid() {
        assert_eq!(
            parse_systemd_listen_fds(Some("4242"), Some("1"), 4242),
            Some(1)
        );
        assert_eq!(
            parse_systemd_listen_fds(Some("4242"), Some("2"), 4242),
            Some(2)
        );
    }

    #[test]
    fn test_parse_systemd_listen_fds_rejects_mismatched_or_invalid() {
        assert_eq!(
            parse_systemd_listen_fds(Some("9999"), Some("1"), 4242),
            None
        );
        assert_eq!(
            parse_systemd_listen_fds(Some("4242"), Some("0"), 4242),
            None
        );
        assert_eq!(
            parse_systemd_listen_fds(Some("not-a-pid"), Some("1"), 4242),
            None
        );
        assert_eq!(parse_systemd_listen_fds(None, Some("1"), 4242), None);
        assert_eq!(parse_systemd_listen_fds(Some("4242"), None, 4242), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_resolve_listener_refuses_to_remove_regular_file() {
        let dir =
            std::env::temp_dir().join(format!("hidrad-activation-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let file_path = dir.join("not-a-socket.txt");
        std::fs::write(&file_path, b"keep-me").expect("write regular file");

        let err = match resolve_listener(Some(&file_path)) {
            Ok(_) => panic!("expected AlreadyExists error for regular file"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(&file_path).expect("regular file should still exist"),
            b"keep-me"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
