#!/bin/bash
# Builds the release binary in Docker and puts it, its checksum and release notes in dist/, ready for:
#   gh release create v$VERSION --title "Pogue $VERSION" dist/pogue-x86_64 dist/pogue-x86_64.sha256 --notes-file dist/NOTES.md
# The asset names stay the same in every release: self-update and releases/latest/download/... rely on them.
# While OLD_ASSET_NAME=1, the binary is also written as wine-uwp-gui-x86_64 (Pogue's name before 0.5, a hard link of
# the same file with its own checksum), which Pogue 0.4 and older update from. Off since 0.6.0: releases carry only pogue-x86_64.
# Refuses uncommitted changes, so a release is always a commit's build.
set -euo pipefail
OLD_ASSET_NAME=0
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -z "$(git status --porcelain)" ] || { echo "error: commit your changes first" >&2; exit 1; }
scripts/build.sh test --release
scripts/build.sh
BIN=target/x86_64-unknown-linux-gnu/release/pogue
"$BIN" --version | grep -qx "pogue $VERSION" || { echo "error: the binary doesn't report $VERSION" >&2; exit 1; }
mkdir -p dist
rm -f dist/pogue-x86_64 dist/wine-uwp-gui-x86_64 dist/*.sha256
cp "$BIN" dist/pogue-x86_64
(cd dist && sha256sum pogue-x86_64 > pogue-x86_64.sha256)
assets="dist/pogue-x86_64 dist/pogue-x86_64.sha256"
if [ "$OLD_ASSET_NAME" = 1 ]; then
    ln -f dist/pogue-x86_64 dist/wine-uwp-gui-x86_64
    (cd dist && sha256sum wine-uwp-gui-x86_64 > wine-uwp-gui-x86_64.sha256)
    assets="$assets dist/wine-uwp-gui-x86_64 dist/wine-uwp-gui-x86_64.sha256"
fi
glibc="$(objdump -T dist/pogue-x86_64 | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)"
cat > dist/NOTES.md <<EOT
Pogue $VERSION, built from $(git rev-parse --short HEAD).

Download \`pogue-x86_64\`, make it executable and run it:

\`\`\`bash
chmod +x pogue-x86_64 && ./pogue-x86_64
\`\`\`

It offers to install itself into your applications menu (Games) and downloads wine-pogue on its first start. x86-64 Linux with
glibc ${glibc#GLIBC_} or newer; wine-pogue itself needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or anything newer) and a Vulkan GPU.
$([ "$OLD_ASSET_NAME" = 1 ] && printf '\n%s\n' "\`wine-uwp-gui-x86_64\` is the same file under Pogue's name before 0.5, so older copies find their update.")

Pogue is under the GPL 3 or later, with an attribution that must be kept: [NOTICE](https://github.com/geoffwoollams/pogue/blob/v$VERSION/NOTICE).
EOT
echo "dist/ is ready for v$VERSION:"
ls -l dist
echo "gh release create v$VERSION --title \"Pogue $VERSION\" $assets --notes-file dist/NOTES.md"
