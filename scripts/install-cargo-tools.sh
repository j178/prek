#!/usr/bin/env sh
# Shared by release runners and Docker builds.
set -eu

# renovate: datasource=crate depName=cargo-auditable
CARGO_AUDITABLE_VERSION=0.7.8
# renovate: datasource=crate depName=rust-audit-info
RUST_AUDIT_INFO_VERSION=0.5.4

# Pin the checksum manifest so the same release works on both Linux build hosts.
CARGO_PORTABLE_VERSION=v0.11.1
CARGO_PORTABLE_SUMS_SHA256=e9fbf8f31cfb1dc833ac8d6a090d6ea8444e9f9bd45d4dfb177e0dd099f095bf

install_cargo_portable() (
    name="cargo-portable-$(rustc --print host-tuple)"
    release="https://github.com/messense/cargo-portable/releases/download/$CARGO_PORTABLE_VERSION"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    cd "$tmp"

    curl -fsSL --retry 3 -O "$release/sha256.sum"
    printf '%s  sha256.sum\n' "$CARGO_PORTABLE_SUMS_SHA256" | sha256sum -c -
    grep -F "$name.tar.xz" sha256.sum > archive.sha256
    curl -fsSL --retry 3 -O "$release/$name.tar.xz"
    sha256sum -c archive.sha256
    tar -xJf "$name.tar.xz" -C "${CARGO_HOME:-$HOME/.cargo}/bin" --strip-components=1 "$name/cargo-portable"
)

if [ "$#" -eq 0 ]; then
    echo "Usage: $0 <cargo-portable|cargo-auditable|rust-audit-info>..." >&2
    exit 1
fi

# Build tools must run on the host even when Cargo has a different default target.
for tool in "$@"; do
    case "$tool" in
        cargo-portable) install_cargo_portable ;;
        cargo-auditable) cargo install cargo-auditable --locked --target host-tuple --version "$CARGO_AUDITABLE_VERSION" ;;
        rust-audit-info) cargo install rust-audit-info --locked --target host-tuple --version "$RUST_AUDIT_INFO_VERSION" ;;
        *) echo "Unknown release tool: $tool" >&2; exit 1 ;;
    esac
done
