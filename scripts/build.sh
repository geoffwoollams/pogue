#!/bin/bash
# Builds Pogue in the Docker build image (docker/Dockerfile), linked against glibc 2.31.
# Usage: scripts/build.sh [cargo arguments]       default: a release build into target/x86_64-unknown-linux-gnu/release/
#        scripts/build.sh test                     run the tests in the container
# The default build also becomes the installed Pogue (~/.local/share/pogue/bin/pogue, as a newer build would make itself
# when started) and, when there's an app/ folder, app/pogue-x86_64. POGUE_NO_INSTALL=1 leaves both alone.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE=pogue-build
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" "$REPO/docker"
mkdir -p "$REPO/.cargo-cache"
args=("$@")
[ ${#args[@]} -gt 0 ] || args=(zigbuild --release --target x86_64-unknown-linux-gnu.2.31)
docker run --rm -u "$(id -u):$(id -g)" -v "$REPO:/src" -w /src \
    -e CARGO_HOME=/src/.cargo-cache -e HOME=/tmp -e ZIG_GLOBAL_CACHE_DIR=/src/target/zig-cache \
    -e CARGO_TERM_COLOR=never "$IMAGE" cargo "${args[@]}"
if [ $# -eq 0 ] && [ -z "${POGUE_NO_INSTALL:-}" ]; then
    out="$REPO/target/x86_64-unknown-linux-gnu/release/pogue"
    # copied beside, then renamed: a running copy keeps its file
    put() { mkdir -p "$(dirname "$2")" && cp "$1" "$2.new" && chmod 755 "$2.new" && mv -f "$2.new" "$2"; }
    put "$out" "${XDG_DATA_HOME:-$HOME/.local/share}/pogue/bin/pogue"
    [ -d "$REPO/app" ] && put "$out" "$REPO/app/pogue-x86_64"
    echo "Installed as ${XDG_DATA_HOME:-$HOME/.local/share}/pogue/bin/pogue"
fi
