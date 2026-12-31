#!/usr/bin/env bash
# Run inside a disposable distribution container with the checkout as the working directory.
set -euo pipefail

. /etc/os-release
case "$ID" in
    ubuntu)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        apt-get install -y --no-install-recommends \
            ca-certificates curl git build-essential cmake pkg-config zlib1g-dev
        ;;
    fedora|rocky)
        dnf install -y ca-certificates git gcc gcc-c++ make cmake pkgconf-pkg-config \
            zlib-devel tar gzip
        # Some images already ship curl-minimal, which conflicts with full curl.
        if ! command -v curl >/dev/null; then
            dnf install -y curl
        fi
        ;;
    *)
        echo "Unsupported build image: $ID" >&2
        exit 1
        ;;
esac

curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | \
    sh -s -- -y --profile minimal --default-toolchain stable
export PATH="$HOME/.cargo/bin:$PATH"
# The host runner owns the read-only checkout. build.rs uses git describe.
git config --global --add safe.directory "$PWD"
git describe --tags --always
export CARGO_TARGET_DIR=/tmp/pumpkin-target
cargo test --release --locked
cargo build --release --locked
"$CARGO_TARGET_DIR/release/pumpkin" --help
tar -czf "/out/pumpkin-$ID-$VERSION_ID-$(uname -m).tar.gz" \
    LICENSE README.md MANUAL.md -C "$CARGO_TARGET_DIR/release" pumpkin
