#!/usr/bin/env bash
# Source this in the build environment so linker paths use its Rust toolchain.
# MSVC targets already enable ICF by default.

linker_flags=

case "$TARGET" in
    *-apple-darwin)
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
        linker_flags="-Clink-arg=-Wl,--icf=all"

        # cargo-portable already selects rust-lld for cross builds.
        host="$(rustc --print host-tuple)"
        if [ "$TARGET" = "$host" ]; then
            lld_dir="$(rustc --print sysroot)/lib/rustlib/$host/bin/gcc-ld"
            test -x "$lld_dir/ld.lld"
            linker_flags="-Clink-arg=-B$lld_dir -Clink-arg=-fuse-ld=lld $linker_flags"
        fi
        ;;
esac

export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$linker_flags"
