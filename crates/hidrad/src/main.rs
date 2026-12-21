//! `hidrad` — privileged stateless hardware daemon for HIDra on Linux.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use hidrad::server::DEFAULT_IDLE_TIMEOUT;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliOptions {
    socket: Option<PathBuf>,
    idle_timeout_secs: Option<u64>,
    show_help: bool,
    show_version: bool,
}

fn parse_args<I, S>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliOptions {
        socket: None,
        idle_timeout_secs: None,
        show_help: false,
        show_version: false,
    };

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let arg = arg.as_ref();
        if arg == "-h" || arg == "--help" {
            opts.show_help = true;
        } else if arg == "-V" || arg == "--version" {
            opts.show_version = true;
        } else if arg == "--socket" {
            let value = iter
                .next()
                .ok_or_else(|| "missing value for --socket".to_string())?;
            let value = value.as_ref();
            if value.is_empty() {
                return Err("missing value for --socket".to_string());
            }
            opts.socket = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--socket=") {
            if value.is_empty() {
                return Err("missing value for --socket".to_string());
            }
            opts.socket = Some(PathBuf::from(value));
        } else if arg == "--idle-timeout-secs" {
            let value = iter
                .next()
                .ok_or_else(|| "missing value for --idle-timeout-secs".to_string())?;
            let secs = value
                .as_ref()
                .parse::<u64>()
                .map_err(|_| format!("invalid --idle-timeout-secs value '{}'", value.as_ref()))?;
            opts.idle_timeout_secs = Some(secs);
        } else if let Some(value) = arg.strip_prefix("--idle-timeout-secs=") {
            let secs = value
                .parse::<u64>()
                .map_err(|_| format!("invalid --idle-timeout-secs value '{value}'"))?;
            opts.idle_timeout_secs = Some(secs);
        } else {
            return Err(format!("unrecognized argument '{arg}'"));
        }
    }

    Ok(opts)
}

fn resolve_idle_timeout(explicit_secs: Option<u64>, systemd_activated: bool) -> Option<Duration> {
    match explicit_secs {
        Some(0) => None,
        Some(secs) => Some(Duration::from_secs(secs)),
        None if systemd_activated => Some(DEFAULT_IDLE_TIMEOUT),
        None => None,
    }
}

fn print_usage() {
    println!(
        "hidrad {}\n\nUSAGE:\n    hidrad [--socket <PATH>] [--idle-timeout-secs <N>]\n\nOPTIONS:\n    --socket <PATH>              UNIX socket path when not systemd socket-activated\n    --idle-timeout-secs <N>      Exit after N idle seconds (0 disables; default: 300 when socket-activated, disabled when bound manually)\n    -h, --help                   Print help information\n    -V, --version                Print version information",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(target_os = "linux")]
fn run(opts: CliOptions) -> Result<(), String> {
    use hidrad::activation::{ListenerSource, resolve_listener};
    use hidrad::auth::PolkitAuthorizer;
    use hidrad::handler::DaemonHandler;
    use hidrad::server::{DEFAULT_IO_TIMEOUT, ServerConfig, run_server};

    let source = resolve_listener(opts.socket.as_deref())
        .map_err(|err| format!("failed to initialize listening socket: {err}"))?;
    let idle_timeout = resolve_idle_timeout(opts.idle_timeout_secs, source.is_systemd_activated());
    let bound_path = match &source {
        ListenerSource::BoundPath { path, .. } => Some(path.clone()),
        ListenerSource::SystemdActivated(_) => None,
    };

    let handler = DaemonHandler::new(PolkitAuthorizer::new());
    let config = ServerConfig {
        idle_timeout,
        io_timeout: DEFAULT_IO_TIMEOUT,
    };

    let result = run_server(source.into_listener(), &handler, config)
        .map_err(|err| format!("server loop exited with error: {err}"));

    if let Some(path) = bound_path {
        let _ = std::fs::remove_file(path);
    }

    result
}

#[cfg(not(target_os = "linux"))]
fn run(_opts: CliOptions) -> Result<(), String> {
    Err("hidrad is only supported on Linux".to_string())
}

fn main() -> ExitCode {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("hidrad: {err}");
            eprintln!("Run 'hidrad --help' for usage.");
            return ExitCode::from(2);
        }
    };

    if opts.show_help {
        print_usage();
        return ExitCode::SUCCESS;
    }
    if opts.show_version {
        println!("hidrad {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    if let Err(err) = run(opts) {
        eprintln!("hidrad: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_args_defaults_and_flags() {
        let empty = parse_args(Vec::<&str>::new()).expect("empty args");
        assert_eq!(empty.socket, None);
        assert_eq!(empty.idle_timeout_secs, None);

        let parsed = parse_args(["--socket", "/tmp/test.sock", "--idle-timeout-secs", "120"])
            .expect("explicit flags");
        assert_eq!(parsed.socket, Some(PathBuf::from("/tmp/test.sock")));
        assert_eq!(parsed.idle_timeout_secs, Some(120));

        let equals =
            parse_args(["--socket=/tmp/eq.sock", "--idle-timeout-secs=0"]).expect("equals flags");
        assert_eq!(equals.socket, Some(PathBuf::from("/tmp/eq.sock")));
        assert_eq!(equals.idle_timeout_secs, Some(0));
    }

    #[test]
    fn test_parse_args_rejects_invalid_input() {
        assert!(parse_args(["--socket"]).is_err());
        assert!(parse_args(["--socket", ""]).is_err());
        assert!(parse_args(["--socket="]).is_err());
        assert!(parse_args(["--idle-timeout-secs", "abc"]).is_err());
        assert!(parse_args(["--unknown"]).is_err());
    }

    #[test]
    fn test_resolve_idle_timeout_policy() {
        assert_eq!(
            resolve_idle_timeout(None, true),
            Some(Duration::from_secs(300))
        );
        assert_eq!(resolve_idle_timeout(None, false), None);
        assert_eq!(
            resolve_idle_timeout(Some(45), false),
            Some(Duration::from_secs(45))
        );
        assert_eq!(resolve_idle_timeout(Some(0), true), None);
    }
}
