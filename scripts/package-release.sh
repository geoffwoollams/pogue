#!/bin/bash
# Builds the release binary in Docker and puts it, its checksum and release notes in dist/, ready for:
#   gh release create v$VERSION --title "UWP Launcher $VERSION" dist/wine-uwp-gui-x86_64 dist/wine-uwp-gui-x86_64.sha256 --notes-file dist/NOTES.md
# The asset names stay the same in every release: self-update and releases/latest/download/... rely on them.
# Refuses uncommitted changes, so a release is always a commit's build.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -z "$(git status --porcelain)" ] || { echo "error: commit your changes first" >&2; exit 1; }
scripts/build.sh test --release
scripts/build.sh
BIN=target/x86_64-unknown-linux-gnu/release/wine-uwp-gui
"$BIN" --version | grep -qx "wine-uwp-gui $VERSION" || { echo "error: the binary doesn't report $VERSION" >&2; exit 1; }
mkdir -p dist
cp "$BIN" dist/wine-uwp-gui-x86_64
(cd dist && sha256sum wine-uwp-gui-x86_64 > wine-uwp-gui-x86_64.sha256)
glibc="$(objdump -T dist/wine-uwp-gui-x86_64 | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)"
cat > dist/NOTES.md <<EOT
UWP Launcher $VERSION, built from $(git rev-parse --short HEAD).

Download \`wine-uwp-gui-x86_64\`, make it executable and run it:

\`\`\`bash
chmod +x wine-uwp-gui-x86_64 && ./wine-uwp-gui-x86_64
\`\`\`

It offers to install itself into your applications menu (Games) and downloads wine-uwp on its first start. x86-64 Linux with
glibc ${glibc#GLIBC_} or newer; wine-uwp itself needs a 2025-or-newer distribution and a Vulkan GPU.
EOT
echo "dist/ is ready for v$VERSION:"
ls -l dist
echo "gh release create v$VERSION --title \"UWP Launcher $VERSION\" dist/wine-uwp-gui-x86_64 dist/wine-uwp-gui-x86_64.sha256 --notes-file dist/NOTES.md"
