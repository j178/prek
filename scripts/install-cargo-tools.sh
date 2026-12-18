#!/usr/bin/env sh
# Shared by release runners, maturin containers, and Docker builds.
set -eu

# renovate: datasource=crate depName=cargo-auditable
CARGO_AUDITABLE_VERSION=0.7.8
# renovate: datasource=crate depName=rust-audit-info
RUST_AUDIT_INFO_VERSION=0.5.4

# Pin the checksum manifest so the same release works on both Linux build hosts.
CARGO_PORTABLE_VERSION=v0.7.3
CARGO_PORTABLE_SUMS_SHA256=f930a72c1c75f15166cef00f6264a9e70975b716f3423c0f48459d9a7d7a3439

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

# Cross-compilation containers may set a default target that cannot run build tools.
for tool in "$@"; do
    case "$tool" in
        cargo-portable) install_cargo_portable ;;
        cargo-auditable) cargo install cargo-auditable --locked --target host-tuple --version "$CARGO_AUDITABLE_VERSION" ;;
        rust-audit-info) cargo install rust-audit-info --locked --target host-tuple --version "$RUST_AUDIT_INFO_VERSION" ;;
        *) echo "Unknown release tool: $tool" >&2; exit 1 ;;
    esac
done
