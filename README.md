<img src="crates/hidra-ui/assets/brand/hidra-wordmark-dark.svg" alt="HIDra" height="56" />

HIDra (Human Interface Device Replacement App) is a lightweight, open-source peripheral configurator written in Rust. Built via protocol reverse-engineering to replace bloated vendor software with fast, native control over mice, keyboards, and headsets.

## Build and Permissions

Build the release binaries (`hidra` CLI and `hidra-ui` desktop app) and grant them the `cap_dac_override+ep` capability so HIDra can query any `/dev/hidraw*` device without vendor-specific udev rules:

```bash
make release
```

This runs `cargo build --release --workspace` as your normal user and then applies `sudo setcap cap_dac_override+ep` to `target/release/hidra` and `target/release/hidra-ui`.

## Usage

Launch the desktop UI (Home Dashboard listing connected devices):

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
