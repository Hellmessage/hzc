#!/usr/bin/env bash
# Build release `hzc` binaries for all supported targets.
#
# Prerequisites (host-dependent):
#   Always: rustup targets for each triple (installed automatically below).
#   Linux GNU cross-builds: zig + cargo-zigbuild
#   Windows MSVC cross-builds from macOS/Linux: cargo-xwin (+ LLVM/clang)
#   Windows MSVC on Windows: Visual Studio Build Tools (native linkers)
#
# Usage:
#   ./scripts/build-release.sh              # all targets
#   ./scripts/build-release.sh <triple> ... # selected triple(s)
#
# Artifacts land in build/bin/hzc-<platform>-<arch>-<version>[.exe].

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

CARGO="${CARGO:-cargo}"
PACKAGE="hzc"
# Align with .cargo/config.toml [build] target-dir = "build"
TARGET_DIR="${TARGET_DIR:-${CARGO_TARGET_DIR:-$ROOT/build}}"
BUILD_DIR="${BUILD_DIR:-$ROOT/build}"

ALL_TARGETS=(
    aarch64-apple-darwin
    x86_64-unknown-linux-gnu
    aarch64-unknown-linux-gnu
    x86_64-pc-windows-msvc
    aarch64-pc-windows-msvc
)

get_version() {
    sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1
}

artifact_ext() {
    case "$1" in
        *-windows-*) printf '.exe' ;;
        *) printf '' ;;
    esac
}

triple_platform() {
    case "$1" in
        *-apple-darwin) printf 'mac' ;;
        *-linux-gnu) printf 'linux' ;;
        *-windows-*) printf 'win' ;;
        *)
            echo "error: unknown platform for triple: $1" >&2
            return 1
            ;;
    esac
}

triple_arch() {
    case "$1" in
        aarch64-*) printf 'arm64' ;;
        x86_64-*) printf 'amd64' ;;
        *)
            echo "error: unknown arch for triple: $1" >&2
            return 1
            ;;
    esac
}

artifact_basename() {
    local triple="$1"
    local version="$2"
    local platform arch ext
    platform="$(triple_platform "$triple")"
    arch="$(triple_arch "$triple")"
    ext="$(artifact_ext "$triple")"
    printf 'hzc-%s-%s-%s%s' "$platform" "$arch" "$version" "$ext"
}

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "error: required command not found: $1" >&2
        exit 1
    fi
}

ensure_target() {
    if ! rustup target list --installed | grep -qx "$1"; then
        echo "→ rustup target add $1"
        rustup target add "$1"
    fi
}

build_target() {
    local triple="$1"
    ensure_target "$triple"

    case "$triple" in
        *-linux-gnu)
            need_cmd zig
            need_cmd cargo-zigbuild
            cargo zigbuild --release -p "$PACKAGE" --target "$triple" --target-dir "$TARGET_DIR"
            ;;
        *-pc-windows-msvc)
            if [[ "$(uname -s)" == MINGW* || "$(uname -s)" == MSYS* || "$(uname -s)" == CYGWIN* ]] \
                || [[ "${OS:-}" == Windows_NT ]]; then
                "$CARGO" build --release -p "$PACKAGE" --target "$triple" --target-dir "$TARGET_DIR"
            else
                need_cmd cargo-xwin
                cargo xwin build --release -p "$PACKAGE" --target "$triple" --target-dir "$TARGET_DIR"
            fi
            ;;
        *-apple-darwin)
            "$CARGO" build --release -p "$PACKAGE" --target "$triple" --target-dir "$TARGET_DIR"
            ;;
        *)
            echo "error: unsupported target triple: $triple" >&2
            exit 1
            ;;
    esac
}

stage_artifact() {
    local triple="$1"
    local version name ext src dst_dir
    version="$(get_version)"
    name="$(artifact_basename "$triple" "$version")"
    ext="$(artifact_ext "$triple")"
    src="$TARGET_DIR/$triple/release/$PACKAGE$ext"
    dst_dir="$BUILD_DIR/bin"
    mkdir -p "$dst_dir"
    cp "$src" "$dst_dir/$name"
    echo "→ $dst_dir/$name"
}

if [[ $# -gt 0 ]]; then
    TARGETS=("$@")
else
    TARGETS=("${ALL_TARGETS[@]}")
fi

for triple in "${TARGETS[@]}"; do
    echo "==> $triple"
    build_target "$triple"
    stage_artifact "$triple"
done

echo "done."
