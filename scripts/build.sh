#!/bin/bash
# Builds Pogue in the Docker build image (docker/Dockerfile), linked against glibc 2.31.
# Usage: scripts/build.sh                          PogueDev, a Pogue to try things out in that has everything of its own beside the
#                                                 regular one, and install it (POGUE_NO_INSTALL=1: only build it, into
#                                                 target/dev/x86_64-unknown-linux-gnu/release/)
#        scripts/build.sh --regular               the regular Pogue, into target/x86_64-unknown-linux-gnu/release/ and, when there's
#                                                 an app/ folder and no POGUE_NO_INSTALL, app/pogue-x86_64. It is never installed
#        scripts/build.sh --arm64                 the regular one for ARM64 Linux, into target/aarch64-unknown-linux-gnu/release/
#        scripts/build.sh test                    run the tests in the container (any cargo arguments)
# For PogueDev: POGUE_DEV_SOURCES, the folder with the runners' repositories whose builds it uses, and POGUE_DEV_TEST_GAMES,
# a folder with games that it only reads. It remembers both.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE=pogue-build
# (an image from before it could build for ARM64, or with another Rust, is built again: its other layers are kept)
has="$(docker image inspect -f '{{index .Config.Labels "pogue.targets"}} {{index .Config.Labels "pogue.rust"}}' "$IMAGE" 2>/dev/null || true)"
rust="$(sed -n 's/^ARG RUST_VERSION=//p' "$REPO/docker/Dockerfile")"
[[ " $has " == *" aarch64 "* && " $has " == *" $rust "* ]] || docker build -t "$IMAGE" "$REPO/docker"
mkdir -p "$REPO/.cargo-cache"
what=""
build=""
if [ $# -eq 0 ]; then
    args=(zigbuild --release --features dev --target-dir target/dev --target x86_64-unknown-linux-gnu.2.31)
    what=dev
    build="$(git -C "$REPO" rev-parse --short HEAD)"
    [ -z "$(git -C "$REPO" status --porcelain)" ] || build="$build and changes"
    build="$build, $(date '+%Y-%m-%d %H:%M')"
elif [ "$1" = --regular ]; then
    [ $# -eq 1 ] || { echo "usage: $0 [--regular | --arm64 | cargo arguments]" >&2; exit 1; }
    args=(zigbuild --release --target x86_64-unknown-linux-gnu.2.31)
    what=regular
elif [ "$1" = --arm64 ]; then
    [ $# -eq 1 ] || { echo "usage: $0 [--regular | --arm64 | cargo arguments]" >&2; exit 1; }
    args=(zigbuild --release --target aarch64-unknown-linux-gnu.2.31)
else
    args=("$@")
fi
docker run --rm --shm-size=1g -u "$(id -u):$(id -g)" -v "$REPO:/src" -v "$(readlink -f "$REPO/../pogue-manager"):/pogue-manager:ro" -w /src \
    -e CARGO_HOME=/src/.cargo-cache -e HOME=/tmp -e ZIG_GLOBAL_CACHE_DIR=/src/target/zig-cache \
    -e CARGO_TERM_COLOR=never -e POGUE_DEV_BUILD="$build" "$IMAGE" cargo "${args[@]}"
[ -z "${POGUE_NO_INSTALL:-}" ] || exit 0
if [ "$what" = dev ]; then
    out="$REPO/target/dev/x86_64-unknown-linux-gnu/release/pogue"
    "$out" --version | grep -q '^PogueDev ' || { echo "this isn't a PogueDev: it isn't installed" >&2; exit 1; }
    "$out" --install-self
    [ -z "${POGUE_DEV_SOURCES:-}" ] || "$out" --dev sources "$POGUE_DEV_SOURCES"
    [ -z "${POGUE_DEV_TEST_GAMES:-}" ] || "$out" --dev test-games "$POGUE_DEV_TEST_GAMES"
elif [ "$what" = regular ] && [ -d "$REPO/app" ]; then
    # copied beside, then renamed: a running copy keeps its file
    cp "$REPO/target/x86_64-unknown-linux-gnu/release/pogue" "$REPO/app/pogue-x86_64.new"
    chmod 755 "$REPO/app/pogue-x86_64.new"
    mv -f "$REPO/app/pogue-x86_64.new" "$REPO/app/pogue-x86_64"
fi
