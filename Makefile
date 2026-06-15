#
# aPLib Rust port — Makefile entry point
#
# Underlying toolchain is cargo; this is a thin wrapper so the build interface
# matches the project convention (`make build`, `make verify`, `make clean`).
#

CARGO ?= cargo
BUILD_DIR := build
BUILD_SCRIPT := scripts/build-release.sh
HOST_TRIPLE := $(shell rustc -vV 2>/dev/null | sed -n 's/^host: //p')
RELEASE_TARGETS := aarch64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-msvc aarch64-pc-windows-msvc

.PHONY: build release release-all release-% check fmt fmt-check lint clean install-bin help

help:
	@echo "Targets:"
	@echo "  build        - release build for the host → $(BUILD_DIR)/bin/"
	@echo "  release-all  - release hzc for all supported triples (see $(BUILD_SCRIPT))"
	@echo "  release-TRIPLE - release hzc for one triple, e.g. make release-aarch64-apple-darwin"
	@echo "  check        - cargo check (std + no_std parsers)"
	@echo "  fmt          - cargo fmt --all"
	@echo "  fmt-check    - cargo fmt --all -- --check"
	@echo "  lint         - cargo clippy on all targets"
	@echo "  clean        - cargo clean + rm $(BUILD_DIR)"

build: release

release:
	$(BUILD_SCRIPT) $(HOST_TRIPLE)

release-all:
	$(BUILD_SCRIPT)

release-%:
	$(BUILD_SCRIPT) $*

check:
	$(CARGO) check --workspace --all-targets
	$(CARGO) check -p hzc-core --no-default-features --features lazy-parsing
	$(CARGO) check -p hzc-core --no-default-features --features legacy-greedy

fmt:
	$(CARGO) fmt --all

fmt-check:
	$(CARGO) fmt --all -- --check

lint:
	$(CARGO) clippy --workspace --all-targets

clean:
	$(CARGO) clean
	rm -rf $(BUILD_DIR)
