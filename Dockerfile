FROM --platform=$BUILDPLATFORM ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd AS build

# Keep the snapshot at least as recent as the Ubuntu base image.
ARG UBUNTU_SNAPSHOT=20261215T000000Z
# renovate: datasource=github-tags depName=rust-lang/rustup
ARG RUSTUP_VERSION=1.29.3

ENV HOME="/root"
WORKDIR $HOME

# Retry apt downloads to handle transient mirror failures.
RUN echo 'Acquire::Retries "3";' > /etc/apt/apt.conf.d/80-retries

# Install dependencies from an Ubuntu snapshot for reproducibility.
# All build dependencies are in main, so skip the other component indexes.
RUN --mount=type=cache,target=/var/lib/apt/lists,sharing=locked \
  sed -i 's/^Components:.*/Components: main/' /etc/apt/sources.list.d/ubuntu.sources \
  && apt install -y --update --no-install-recommends ca-certificates \
  && apt install -y --update --snapshot "${UBUNTU_SNAPSHOT}" --no-install-recommends \
  build-essential \
  curl \
  xz-utils

# Install a pinned rustup release.
RUN curl --proto '=https' --tlsv1.2 -sSf \
  "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/$(uname -m)-unknown-linux-gnu/rustup-init" \
  -o rustup-init \
  && chmod +x rustup-init \
  && ./rustup-init -y --profile minimal --default-toolchain none \
  && rm rustup-init
ENV PATH="$HOME/.cargo/bin:$PATH"

# Share the host toolchain and build tools across both target platforms.
COPY rust-toolchain.toml rust-toolchain.toml
RUN rustup toolchain install
COPY scripts/install-cargo-tools.sh scripts/install-cargo-tools.sh
RUN scripts/install-cargo-tools.sh cargo-portable cargo-auditable rust-audit-info

ARG TARGETPLATFORM
RUN case "$TARGETPLATFORM" in \
  "linux/arm64") echo "aarch64-unknown-linux-musl" > rust_target.txt ;; \
  "linux/amd64") echo "x86_64-unknown-linux-musl" > rust_target.txt ;; \
  *) exit 1 ;; \
  esac && rustup target add "$(cat rust_target.txt)"

# Build
COPY ./Cargo.toml Cargo.toml
COPY ./Cargo.lock Cargo.lock
COPY crates crates
RUN target="$(cat rust_target.txt)" \
  && cargo portable auditable build --locked --bin prek --release --target "$target" \
  && cp "target/$target/release/prek" /prek \
  && rust-audit-info /prek > /dev/null

# The scratch image has no dynamic loader or shared libraries.
RUN readelf -l -d /prek > headers.txt && ! grep -E 'INTERP|NEEDED' headers.txt

FROM scratch
COPY --from=build /prek /
COPY LICENSE crates/prek/THIRD_PARTY_NOTICES /usr/share/licenses/prek/
WORKDIR /io
ENTRYPOINT ["/prek"]
