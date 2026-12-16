# HIDra
HIDra (Human Interface Device Replacement App) is a lightweight, open-source peripheral configurator written in Rust. Built via protocol reverse-engineering to replace bloated vendor software with fast, native control over mice, keyboards, and headsets.

## Build and Permissions

Build the release binary and grant it the `cap_dac_override+ep` capability so HIDra can query any `/dev/hidraw*` device without vendor-specific udev rules:

```bash
make release
```

This runs `cargo build --release` as your normal user and then applies `sudo setcap cap_dac_override+ep target/release/hidra` to the compiled binary.

## Usage

List connected HID devices:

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

Run the workspace test suite or lint/format checks:

```bash
make test
make check
```
