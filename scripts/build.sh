#!/bin/bash
# Builds Pogue in the Docker build image (docker/Dockerfile), linked against glibc 2.31.
# Usage: scripts/build.sh [cargo arguments]       default: a release build into target/x86_64-unknown-linux-gnu/release/
#        scripts/build.sh --arm64                 the one for ARM64 Linux, into target/aarch64-unknown-linux-gnu/release/
#        scripts/build.sh test                     run the tests in the container
# The default build also becomes the installed Pogue (~/.local/share/pogue/bin/pogue, as a newer build would make itself
# when started) and, when there's an app/ folder, app/pogue-x86_64. POGUE_NO_INSTALL=1 leaves both alone. The ARM64 one is
# never installed.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE=pogue-build
# (an image from before it could build for ARM64, or with another Rust, is built again: its other layers are kept)
has="$(docker image inspect -f '{{index .Config.Labels "pogue.targets"}} {{index .Config.Labels "pogue.rust"}}' "$IMAGE" 2>/dev/null || true)"
rust="$(sed -n 's/^ARG RUST_VERSION=//p' "$REPO/docker/Dockerfile")"
[[ " $has " == *" aarch64 "* && " $has " == *" $rust "* ]] || docker build -t "$IMAGE" "$REPO/docker"
mkdir -p "$REPO/.cargo-cache"
install=""
if [ $# -eq 0 ]; then
    args=(zigbuild --release --target x86_64-unknown-linux-gnu.2.31)
    install=1
elif [ "$1" = --arm64 ]; then
    [ $# -eq 1 ] || { echo "usage: $0 [--arm64 | cargo arguments]" >&2; exit 1; }
    args=(zigbuild --release --target aarch64-unknown-linux-gnu.2.31)
else
    args=("$@")
fi
docker run --rm -u "$(id -u):$(id -g)" -v "$REPO:/src" -v "$(readlink -f "$REPO/../pogue-manager"):/pogue-manager:ro" -w /src \
    -e CARGO_HOME=/src/.cargo-cache -e HOME=/tmp -e ZIG_GLOBAL_CACHE_DIR=/src/target/zig-cache \
    -e CARGO_TERM_COLOR=never "$IMAGE" cargo "${args[@]}"
if [ -n "$install" ] && [ -z "${POGUE_NO_INSTALL:-}" ]; then
    out="$REPO/target/x86_64-unknown-linux-gnu/release/pogue"
    # copied beside, then renamed: a running copy keeps its file
    put() { mkdir -p "$(dirname "$2")" && cp "$1" "$2.new" && chmod 755 "$2.new" && mv -f "$2.new" "$2"; }
    put "$out" "${XDG_DATA_HOME:-$HOME/.local/share}/pogue/bin/pogue"
    [ -d "$REPO/app" ] && put "$out" "$REPO/app/pogue-x86_64"
    echo "Installed as ${XDG_DATA_HOME:-$HOME/.local/share}/pogue/bin/pogue"
fi
