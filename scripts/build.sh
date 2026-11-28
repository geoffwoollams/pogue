#!/bin/bash
# Builds UWP Launcher in the Docker build image (docker/Dockerfile), linked against glibc 2.31.
# Usage: scripts/build.sh [cargo arguments]       default: a release build into target/x86_64-unknown-linux-gnu/release/
#        scripts/build.sh test                     run the tests in the container
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE=wine-uwp-gui-build
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" "$REPO/docker"
mkdir -p "$REPO/.cargo-cache"
args=("$@")
[ ${#args[@]} -gt 0 ] || args=(zigbuild --release --target x86_64-unknown-linux-gnu.2.31)
docker run --rm -u "$(id -u):$(id -g)" -v "$REPO:/src" -w /src \
    -e CARGO_HOME=/src/.cargo-cache -e HOME=/tmp -e ZIG_GLOBAL_CACHE_DIR=/src/target/zig-cache \
    -e CARGO_TERM_COLOR=never "$IMAGE" cargo "${args[@]}"
