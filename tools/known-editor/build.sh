#!/bin/bash
# Builds the known games' editor (pogue-known-editor) in Pogue's Docker build image, and puts it in Pogue's stuff/
# folder (not committed). It is for whoever keeps wine-pogue-downloads' knownapps.json, never shipped with Pogue.
# Usage: tools/known-editor/build.sh          then: stuff/pogue-known-editor [knownapps.json]
#        tools/known-editor/build.sh test     run its tests
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
IMAGE=pogue-build
docker image inspect "$IMAGE" >/dev/null 2>&1 || docker build -t "$IMAGE" "$REPO/docker"
mkdir -p "$REPO/.cargo-cache"
args=("$@")
[ ${#args[@]} -gt 0 ] || args=(build --release)
docker run --rm -u "$(id -u):$(id -g)" -v "$REPO:/src" -w /src/tools/known-editor \
    -e CARGO_HOME=/src/.cargo-cache -e HOME=/tmp -e CARGO_TERM_COLOR=never "$IMAGE" cargo "${args[@]}"
if [ $# -eq 0 ]; then
    mkdir -p "$REPO/stuff"
    cp "$HERE/target/release/pogue-known-editor" "$REPO/stuff/pogue-known-editor.new"
    mv -f "$REPO/stuff/pogue-known-editor.new" "$REPO/stuff/pogue-known-editor"
    echo "Built: $REPO/stuff/pogue-known-editor"
fi
