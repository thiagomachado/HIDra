.PHONY: release test check clean

release:
	cargo build --release
	sudo setcap cap_dac_override+ep target/release/hidra

test:
	cargo test --workspace

check:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings

clean:
	cargo clean
