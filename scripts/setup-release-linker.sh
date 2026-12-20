#!/usr/bin/env bash
# Source this in the build environment so linker paths use its Rust toolchain.
# MSVC targets already enable ICF by default.

linker_flags=

case "$TARGET" in
    *-apple-darwin)
        if [ -z "${SDKROOT:-}" ]; then
            SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
            export SDKROOT
        fi
        linker_flags="-Clinker=rust-lld -Clinker-flavor=ld64.lld -Clink-arg=--icf=safe"
        ;;
    *-pc-windows-msvc)
        linker_flags="-Ctarget-feature=+crt-static"
        if [ "$TARGET" = aarch64-pc-windows-msvc ]; then
            # link.exe can corrupt ARM64 PGO profiles.
            # https://github.com/rust-lang/rust/issues/156675
            linker="$(cygpath -m "$(rustc --print sysroot)")/lib/rustlib/$TARGET/bin/rust-lld.exe"
            linker_flags="$linker_flags -Clinker=$linker -Clinker-flavor=lld-link"
        fi
        ;;
    *-linux-*)
        # cargo-portable selects rust-lld for all Linux targets.
        portable_env=$(cargo portable env --target "$TARGET${GLIBC:+.$GLIBC}")
        eval "$portable_env"
        linker_flags="-Clink-arg=-Wl,--icf=all"
        ;;
esac

export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$linker_flags"
