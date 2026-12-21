.PHONY: setup release install-daemon uninstall-daemon test check coverage clean

PREFIX ?= /usr/local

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

install-daemon:
	@test -f target/release/hidrad || { echo "Error: target/release/hidrad not found. Run 'make release' first." >&2; exit 1; }
	install -Dm755 target/release/hidrad $(PREFIX)/bin/hidrad
	install -Dm644 packaging/linux/sysusers.d/hidrad.conf /etc/sysusers.d/hidrad.conf
	install -Dm644 packaging/linux/udev/99-hidrad.rules /etc/udev/rules.d/99-hidrad.rules
	install -Dm644 packaging/linux/systemd/hidrad.socket /etc/systemd/system/hidrad.socket
	install -d /etc/systemd/system
	sed 's|/usr/local/bin/hidrad|$(PREFIX)/bin/hidrad|g' packaging/linux/systemd/hidrad.service > /etc/systemd/system/hidrad.service
	chmod 644 /etc/systemd/system/hidrad.service
	install -Dm644 packaging/linux/polkit/io.github.hidra.policy /usr/share/polkit-1/actions/io.github.hidra.policy
	systemd-sysusers
	udevadm control --reload-rules && udevadm trigger --subsystem-match=hidraw
	systemctl daemon-reload
	systemctl enable --now hidrad.socket
	systemctl try-restart hidrad.service

uninstall-daemon:
	-systemctl disable --now hidrad.socket hidrad.service
	rm -f $(PREFIX)/bin/hidrad \
		/etc/sysusers.d/hidrad.conf \
		/etc/udev/rules.d/99-hidrad.rules \
		/etc/systemd/system/hidrad.socket \
		/etc/systemd/system/hidrad.service \
		/usr/share/polkit-1/actions/io.github.hidra.policy
	udevadm control --reload-rules && udevadm trigger --subsystem-match=hidraw
	systemctl daemon-reload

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
