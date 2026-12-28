<img src="crates/hidra-ui/assets/brand/hidra-wordmark-dark.svg" alt="HIDra" height="56" />

HIDra (Human Interface Device Replacement App) is a lightweight, open-source peripheral configurator written in Rust. Built via protocol reverse-engineering to replace bloated vendor software with fast, native control over mice, keyboards, and headsets.

## Build and Daemon Installation (Linux)

Build the release binaries (`hidra` CLI, `hidra-ui` desktop app, and `hidrad` hardware daemon) without any elevated capabilities on the client binaries:

```bash
make release
```

On Linux, install and enable the isolated `hidrad` systemd socket-activated daemon (dedicated `hidrad` user/group, generic `hidraw` udev rule, systemd hardening, and Polkit policy):

```bash
sudo make install-daemon
```

`hidrad` starts automatically on demand via `/run/hidrad/hidrad.sock` whenever `hidra-ui` or `hidra` connects, and exits after 5 minutes of inactivity. Neither `hidra` nor `hidra-ui` needs `sudo` or `setcap`.

To remove the daemon and system files:

```bash
sudo make uninstall-daemon
```

## Usage

Launch the desktop UI (Home Dashboard listing connected devices and Mouse Detail view with live DPI, polling rate, and profile mode controls):

```bash
./target/release/hidra-ui
```

List connected HID devices via CLI:

```bash
./target/release/hidra list
```

Show extra protocol details, receiver slot, device path, and diagnostic notes:

```bash
./target/release/hidra list --verbose
```

Output the device list as JSON:

```bash
./target/release/hidra list --json
```

For local development without `hidrad`, pass `--direct` to the CLI or set `HIDRA_DIRECT=1` (Windows and macOS run in-process by default).

## Development

Install local Rust development tooling (`rustfmt`, `clippy`, `llvm-tools-preview`, `cargo-llvm-cov`, and verify Linux `pkg-config` / `libudev` headers) on first setup:

```bash
make setup
```

Run the workspace test suite, lint/format checks, or local coverage report (`make coverage` runs `make setup` automatically if coverage prerequisites are missing):

```bash
make test
make check
make coverage
```

### Testing & Hardware Isolation

Default tests (`make test` / `cargo test --workspace`) must never depend on locally attached HID devices, `/dev/hidraw*`, `/sys/class/hidraw`, or `HidapiBackend::new()`. Protocol, discovery, and CLI tests must use mocked `HidBackend` / `HidTransport` implementations, and any future live-hardware tests must be gated with `#[ignore]`.

Test suites follow a uniform workspace layout: public API tests for `hidra-core` live in `crates/hidra-core/tests/` (sharing `tests/common/mod.rs`), white-box unit tests live in external `tests.rs` modules declared via `#[cfg(test)] mod tests;` (sharing crate-local `test_support.rs` modules), and parametric input-to-output cases use `rstest` with named `#[case::...]` entries.

## License

HIDra is licensed under the [GNU General Public License v3.0](LICENSE).

> **Disclaimer:** This software is distributed in the hope that it will be useful, but **WITHOUT ANY WARRANTY**; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. Use it at your own risk. See the [LICENSE](LICENSE) file for more details.

---

If you liked HIDra or found it useful, please consider leaving a star on the repository! ⭐
