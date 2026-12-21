.PHONY: setup release test check coverage clean

setup:
	@if [ "$$(uname -s)" = "Linux" ]; then \
		if ! command -v pkg-config >/dev/null 2>&1 || ! pkg-config --exists libudev; then \
			echo "Error: pkg-config and libudev development headers are required on Linux (e.g. libudev-dev on Debian/Ubuntu, systemd-libs on Arch, systemd-devel on Fedora)." >&2; \
			exit 1; \
		fi; \
	fi
	rustup component add rustfmt clippy llvm-tools-preview
	@if ! command -v cargo-llvm-cov >/dev/null 2>&1; then \
		cargo install cargo-llvm-cov --locked; \
	fi

release:
	cargo build --release --workspace
	sudo setcap cap_dac_override+ep target/release/hidra
#	sudo setcap cap_dac_override+ep target/release/hidra-ui
# 	Do not grant CAP_DAC_OVERRIDE to the GUI binary (hidra-ui).

test:
	cargo test --workspace

check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings

coverage:
	@if ! command -v cargo-llvm-cov >/dev/null 2>&1 || ! rustup component list --installed | grep -q '^llvm-tools'; then \
		echo "Missing coverage prerequisites; running make setup..."; \
		$(MAKE) setup; \
	fi
	cargo llvm-cov --workspace --all-targets

clean:
	cargo clean
