# Build environment for Pogue. The binary is linked against glibc 2.31 (through cargo-zigbuild), so it runs on
# any distribution from 2021 on, whatever this image's own glibc is.
FROM debian:trixie
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential pkg-config curl ca-certificates git xz-utils python3 \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/opt/zig:$PATH
ARG RUST_VERSION=1.89.0
ARG ZIG_VERSION=0.13.0
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION" \
 && curl -fsSL "https://ziglang.org/download/$ZIG_VERSION/zig-linux-x86_64-$ZIG_VERSION.tar.xz" | tar -xJ -C /opt \
 && mv "/opt/zig-linux-x86_64-$ZIG_VERSION" /opt/zig \
 && cargo install --locked cargo-zigbuild@0.19.8 \
 && rm -rf /opt/cargo/registry /opt/cargo/git \
 && chmod -R a+rwX /opt/cargo /opt/rustup
# Pogue for ARM64 Linux is cross-compiled here too (scripts/build.sh --arm64, which looks for this label)
RUN rustup target add aarch64-unknown-linux-gnu && chmod -R a+rwX /opt/rustup
LABEL pogue.targets="x86_64 aarch64" pogue.rust="$RUST_VERSION"
