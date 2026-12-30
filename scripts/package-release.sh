#!/bin/bash
# usage: scripts/package-release.sh [--no-arm64]
# Builds the release binaries in Docker, for x86-64 and (without --no-arm64) for ARM64 Linux, and puts them, their checksums and release
# notes in dist/, ready for the `gh release create` command it prints at its end.
# The asset names stay the same in every release: self-update and releases/latest/download/... rely on them. Each Pogue
# updates itself from the file for its own kind of computer (ASSET in src/selfinstall.rs), and takes the runner for it
# (ASSET in src/runtime.rs): both are checked here, the ARM64 one's by running it with qemu-aarch64.
# While OLD_ASSET_NAME=1, the x86-64 binary is also written as wine-uwp-gui-x86_64 (Pogue's name before 0.5, a hard link of
# the same file with its own checksum), which Pogue 0.4 and older update from. Off since 0.6.0.
# ARM64_ROOT: a folder with an ARM64 Linux's libraries (lib/ld-linux-aarch64.so.1, libc), for qemu; default: the one in
# wine-pogue's build folder, else Debian's cross-building packages' (libc6-arm64-cross).
# With each binary go the same one packed (.xz), and what changed since the release before (pogue-<arch>.from-<tag>.delta, made from the
# newest one on GitHub); SHA256SUMS has the checksums of all of these.
# Refuses uncommitted changes, so a release is always a commit's build.
set -euo pipefail
OLD_ASSET_NAME=0
ARCHES="x86_64 aarch64"
case "${1:-}" in
    "") ;;
    --no-arm64) ARCHES="x86_64" ;;
    *) echo "usage: scripts/package-release.sh [--no-arm64]" >&2; exit 2 ;;
esac
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
die() { echo "error: $*" >&2; exit 1; }
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -z "$(git status --porcelain)" ] || die "commit your changes first"
[ -x vendor/pogue-update/release_deltas.py ] || die "vendor/pogue-update has no release_deltas.py: it is in pogue-overlay's update/"
vendor/pogue-update/release_deltas.py --check || exit 1
scripts/crate-licenses.py --check || exit 1
arm64() { [[ "$ARCHES" = *aarch64* ]]; }
if arm64 && [ -z "${ARM64_ROOT:-}" ]; then
    for ARM64_ROOT in "$HOME/src/wine-uwp/build/arm64/tc/root" /usr/aarch64-linux-gnu; do
        [ ! -e "$ARM64_ROOT/lib/ld-linux-aarch64.so.1" ] || break
    done
fi
! arm64 || { command -v qemu-aarch64 >/dev/null && [ -e "$ARM64_ROOT/lib/ld-linux-aarch64.so.1" ]; } ||
    die "checking the ARM64 Pogue needs qemu-aarch64 (qemu-user) and an ARM64 Linux's libraries: libc6-arm64-cross, or ARM64_ROOT"
# (not a release build: that has none of the tests' shorter times and other ways in)
# Arcade mode's tests need user namespaces, which a container may not make: with TESTED naming the commit, `cargo test` has
# passed for it outside one
[ "${TESTED:-}" = "$(git rev-parse HEAD)" ] || scripts/build.sh test
scripts/build.sh --regular
! arm64 || scripts/build.sh --arm64

mkdir -p dist
rm -f dist/pogue-x86_64 dist/pogue-aarch64 dist/wine-uwp-gui-x86_64 dist/*.sha256 dist/pogue-*.xz dist/pogue-*.delta dist/SHA256SUMS
assets=""
for arch in $ARCHES; do
    f="dist/pogue-$arch"
    cp "target/$arch-unknown-linux-gnu/release/pogue" "$f"
    case "$arch" in
        x86_64) machine="X86-64"; run=() ;;
        aarch64) machine="AArch64"; run=(qemu-aarch64 -L "$ARM64_ROOT") ;;
    esac
    ! LC_ALL=C grep -qE 'PogueDev|pogue-dev' "$f" || die "$f has something of PogueDev's in it"
    LC_ALL=C readelf -h "$f" | grep -q "Machine:.*$machine" || die "$f isn't a program for $arch"
    "${run[@]}" "./$f" --version | grep -qx "pogue $VERSION" || die "$f doesn't report $VERSION"
    [ "$("${run[@]}" "./$f" --test-assets)" = "pogue-$arch wine-pogue-$arch.tar.xz" ] ||
        die "$f doesn't update itself from pogue-$arch, or doesn't install wine-pogue-$arch.tar.xz"
    (cd dist && sha256sum "pogue-$arch" > "pogue-$arch.sha256")
    xz -9 -k "$f"
    assets="$assets $f $f.sha256 $f.xz"
done
if [ "$OLD_ASSET_NAME" = 1 ]; then
    ln -f dist/pogue-x86_64 dist/wine-uwp-gui-x86_64
    (cd dist && sha256sum wine-uwp-gui-x86_64 > wine-uwp-gui-x86_64.sha256)
    assets="$assets dist/wine-uwp-gui-x86_64 dist/wine-uwp-gui-x86_64.sha256"
fi
vendor/pogue-update/release_deltas.py pogue "v$VERSION" dist $(printf 'pogue-%s ' $ARCHES) \
    --only $(printf 'pogue-%s.xz ' $ARCHES) $([ "$OLD_ASSET_NAME" = 0 ] || echo wine-uwp-gui-x86_64)
for f in $(sed -n 's/^[0-9a-f]*  \(.*\.delta\)$/\1/p' dist/SHA256SUMS) SHA256SUMS; do assets="$assets dist/$f"; done
glibc="$(for arch in $ARCHES; do f="dist/pogue-$arch"; LC_ALL=C readelf -V "$f"; done | grep -o 'GLIBC_[0-9.]*[0-9]' | sort -uV | tail -1)"
cat > dist/NOTES.md <<EOT
Pogue $VERSION, built from $(git rev-parse --short HEAD).

| Your computer | Download |
| --- | --- |
| x86-64 (Intel and AMD: most PCs, the Steam Deck) | \`pogue-x86_64\` |
$(! arm64 || echo '| ARM64 (`uname -m` says `aarch64`) | `pogue-aarch64` |')

Make it executable and run it:

\`\`\`bash
chmod +x pogue-\$(uname -m) && ./pogue-\$(uname -m)
\`\`\`

It offers to install itself into your applications menu (Games) and downloads the wine-pogue runner for your computer on its
first start. It needs glibc ${glibc#GLIBC_} or newer; wine-pogue itself needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36
or anything newer) and a Vulkan GPU.

$(! arm64 || cat <<ARM
On ARM64 computers, Windows games run on wine-pogue's ARM64 runner. What the other games run on (Android, Xbox, DOS) is
downloaded for ARM64 once there is one for it; until then Pogue says that it isn't made for ARM64 computers yet.
ARM
)
$([ "$OLD_ASSET_NAME" = 1 ] && printf '\n%s\n' "\`wine-uwp-gui-x86_64\` is the same file as \`pogue-x86_64\` under Pogue's name before 0.5, so older copies find their update.")

Pogue is under the GPL 3 or later, with an attribution that must be kept: [NOTICE](https://github.com/geoffwoollams/pogue/blob/v$VERSION/NOTICE).
EOT
echo "dist/ is ready for v$VERSION:"
ls -l dist
echo "gh release create v$VERSION --title \"Pogue $VERSION\"$assets --notes-file dist/NOTES.md"
