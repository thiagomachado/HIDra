use std::fs;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn read_workspace_file(rel_path: &str) -> String {
    let path = workspace_root().join(rel_path);
    assert!(path.exists(), "expected file to exist: {}", path.display());
    let contents = fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    assert!(
        !contents.trim().is_empty(),
        "expected non-empty file: {}",
        path.display()
    );
    contents
}

#[test]
fn all_linux_packaging_files_exist_and_are_non_empty() {
    let files = [
        "packaging/linux/sysusers.d/hidrad.conf",
        "packaging/linux/udev/99-hidrad.rules",
        "packaging/linux/systemd/hidrad.socket",
        "packaging/linux/systemd/hidrad.service",
        "packaging/linux/polkit/io.github.hidra.policy",
    ];

    for rel_path in files {
        let _ = read_workspace_file(rel_path);
    }
}

#[test]
fn sysusers_conf_defines_hidrad_system_user() {
    let contents = read_workspace_file("packaging/linux/sysusers.d/hidrad.conf");
    assert!(
        contents.contains("u hidrad -"),
        "expected sysusers entry for hidrad, got:\n{contents}"
    );
}

#[test]
fn udev_rules_grant_hidraw_access_to_hidrad_group() {
    let contents = read_workspace_file("packaging/linux/udev/99-hidrad.rules");
    assert!(
        contents.contains(r#"SUBSYSTEM=="hidraw", GROUP="hidrad", MODE="0660""#),
        "expected generic hidraw udev rule, got:\n{contents}"
    );
}

#[test]
fn systemd_socket_configures_runtime_socket_activation() {
    let contents = read_workspace_file("packaging/linux/systemd/hidrad.socket");
    for required in [
        "ListenStream=/run/hidrad/hidrad.sock",
        "RuntimeDirectory=hidrad",
        "SocketUser=hidrad",
        "SocketGroup=hidrad",
        "SocketMode=0666",
        "WantedBy=sockets.target",
    ] {
        assert!(
            contents.contains(required),
            "hidrad.socket missing '{required}':\n{contents}"
        );
    }
}

#[test]
fn systemd_service_enforces_hardening_without_breaking_polkit() {
    let contents = read_workspace_file("packaging/linux/systemd/hidrad.service");
    for required in [
        "Requires=hidrad.socket",
        "After=hidrad.socket dbus.service",
        "User=hidrad",
        "Group=hidrad",
        "DevicePolicy=closed",
        "DeviceAllow=char-hidraw rw",
        "ProtectSystem=strict",
        "ProtectHome=true",
        "PrivateTmp=true",
        "NoNewPrivileges=true",
        "CapabilityBoundingSet=",
        "AmbientCapabilities=",
        "PrivateNetwork=true",
        "RestrictAddressFamilies=AF_UNIX",
        "RestrictNamespaces=true",
        "LockPersonality=true",
        "MemoryDenyWriteExecute=true",
        "SystemCallFilter=@system-service",
        "SystemCallArchitectures=native",
        "ReadOnlyPaths=/sys/bus/usb/devices /sys/devices",
    ] {
        assert!(
            contents.contains(required),
            "hidrad.service missing '{required}':\n{contents}"
        );
    }

    for forbidden in ["ProtectProc=invisible", "CAP_DAC_OVERRIDE"] {
        assert!(
            !contents.contains(forbidden),
            "hidrad.service must not contain '{forbidden}':\n{contents}"
        );
    }
}

#[test]
fn polkit_policy_defines_read_and_configure_actions() {
    let contents = read_workspace_file("packaging/linux/polkit/io.github.hidra.policy");
    for required in [
        "io.github.hidra.read",
        "io.github.hidra.configure",
        "<allow_active>yes</allow_active>",
        "<allow_inactive>no</allow_inactive>",
        "<allow_any>auth_admin</allow_any>",
    ] {
        assert!(
            contents.contains(required),
            "io.github.hidra.policy missing '{required}':\n{contents}"
        );
    }
    assert_eq!(
        contents
            .matches(
                r#"<annotate key="org.freedesktop.policykit.owner">unix-user:hidrad</annotate>"#
            )
            .count(),
        2,
        "both Polkit actions must declare unix-user:hidrad as action owner:\n{contents}"
    );
}

#[test]
fn makefile_does_not_use_setcap_and_provides_daemon_targets() {
    let contents = read_workspace_file("Makefile");
    assert!(
        !contents.contains("setcap cap_dac_override"),
        "Makefile must not invoke setcap cap_dac_override:\n{contents}"
    );
    assert!(
        contents.contains("install-daemon:"),
        "Makefile must define install-daemon target:\n{contents}"
    );
    assert!(
        contents.contains("uninstall-daemon:"),
        "Makefile must define uninstall-daemon target:\n{contents}"
    );
}
