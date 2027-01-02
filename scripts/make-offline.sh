#!/bin/bash
# Makes the offline installer, dist/offline/PogueOffline.sh: one file that sets up Pogue and wine-pogue on a computer
# without internet the same as a normal install does with it, or brings an install up to date (never to an older
# version). For my own computers only: it carries files that aren't ours to give (Microsoft's frameworks and runtimes,
# the Windows 3.x runtimes, OpenH264, the known games' pictures), so it is never published, uploaded or committed.
#
# It holds, each checked against its SHA-256:
# - Pogue: app/pogue-x86_64 (the latest build) unless the latest release is newer, then the release's;
# - wine-pogue's runner (wine-pogue-x86_64.tar.xz, the latest release's; from an older release the complete one under the
#   name it has there, as Pogue picks it);
# - every file of wine-pogue's downloads.txt (as published) and of uwptool.py's built-in tables: frameworks, CoreCLR,
#   the Windows 3.x runtimes, the Best of Entertainment Pack, DOSBox-X, OpenH264, and
#   Electron when the runner doesn't have that version;
# - the known games list (knownapps.json) and every picture it names;
# - the CJK font Pogue downloads for Chinese, Japanese and Korean (src/ui/fonts.rs's CJK_URLS and CJK_SHA256);
# - what Android games run on: every file of waydroid-pogue's downloads_waydroid.txt (both ARM translators, so the
#   installer suits any computer). The list and its files come from a checkout (~/src/waydroid-pogue, or
#   $WAYDROID_POGUE_SRC: its dist/<version>/) when there is one, else from their addresses;
# - what Xbox 360 games run on: every file of xenia-pogue's downloads_xenia.txt (the program and the game patches), from
#   ~/src/xenia-pogue (or $XENIA_POGUE_SRC) in the same way;
# - what original Xbox games run on: every file of xbox-pogue's downloads_xbox.txt, from ~/src/xbox-pogue (or
#   $XBOX_POGUE_SRC) in the same way. Left out while there is no such list, or nothing in it;
# - what PlayStation, PlayStation 2 and PlayStation 3 games run on: every file of downloads_psx.txt, downloads_ps2.txt (with
#   PCSX2's game patches) and downloads_ps3.txt (with the console's own software, from Sony's server), from ~/src/psx-pogue,
#   ps2-pogue and ps3-pogue (or $PSX_POGUE_SRC, $PS2_POGUE_SRC, $PS3_POGUE_SRC) in the same way, and RPCS3's settings and
#   patches for games, from its server. Left out while the list has no program. A PlayStation 2's BIOS is in it only when
#   you give yours with --console-files;
# - the other runners for Windows games, which Settings offers: every file of src/runners.txt.
# A file in wine-pogue's dist/ (~/src/wine-uwp, or $WINE_POGUE_SRC), or DOSBox-X's archive in dosbox-x-pogue's
# dist/<tag>/ (~/src/dosbox-x-pogue, or $DOSBOX_X_POGUE_SRC), with the published file's checksum is taken from there; the
# rest is downloaded once and kept in dist/offline-cache/ for the next run.
#
# PogueOffline.sh is a shell header and a .tar.xz payload, whose SHA-256 the header checks before unpacking anything.
# It leaves the computer as a normal install that has downloaded everything does, every file where Pogue and wine-pogue
# keep their downloads, so they find them as they would their own and update as usual once there is internet:
# - Pogue installs itself (pogue --install-self: ~/.local/share/pogue/bin/pogue, its menu entry and file types; an
#   install from before 0.5 moves to the new folders first);
# - the runner is unpacked into ~/.local/share/pogue/runners/wine-pogue (INSTALLED_TAG), as Pogue does (runtime.rs); the
#   runners of older releases (runners/gecko, normal, 64only) are removed (every game runs on this one);
# - the known games list and pictures go into Pogue's cache (~/.cache/pogue/knownapps.json, known-art/<sha256>.png);
# - the CJK font into ~/.local/share/pogue/fonts, where Pogue downloads it to (unless one is there);
# - downloads.txt into ~/.cache/wine-pogue, the Windows 3.x runtimes and DOSBox-X into Wine's download cache
#   (~/.cache/wine/win16), where win16rt looks before downloading;
# - the frameworks, CoreCLR, OpenH264 and Electron are put into wine-pogue's store (~/.local/share/wine-pogue) by the
#   runner's own uwptool.py, as its fetch-frameworks does, from the installer's copies instead of their addresses;
# - what Android games run on into Pogue's cache (~/.cache/pogue/android: the list, and each file under its SHA-256),
#   where Pogue looks before downloading (android.rs): still only set up when the first Android game is added;
# - what Xbox and PlayStation games run on into ~/.cache/pogue/xbox, xbox360, psx, ps2 and ps3 in the same way (consoles.rs),
#   and the other runners for Windows games into ~/.cache/pogue/wine-runners (runners.rs);
# - your own console files into ~/.cache/pogue/<console>/own, where Pogue looks when the first game is added (ps2.rs);
# - the archives of what is unpacked here, or was before (the runner, the frameworks, Electron, a console's software), are kept as
#   they came too, in ~/.cache/pogue/given with its list kept.json (given.rs): other computers without internet can be given them;
# - then Pogue's first setup runs (pogue --fetch-frameworks: its prefixes, the Windows 3.x runtimes, DOSBox-X), finding
#   everything there already.
# Anything new Pogue or wine-pogue downloads on players' machines belongs here too, put where they keep it.
#
# Usage: scripts/make-offline.sh [--pogue FILE] [--runner FILE] [--console-files ps2=FOLDER]
#   --pogue FILE    this Pogue binary instead (a test build)
#   --runner FILE   this runner archive instead (a test build: its folder, wine-<tag>, gives its tag)
#   --console-files ps2=FOLDER
#                   the BIOS of your own PlayStation 2 too: every file in FOLDER
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
WINE_POGUE_SRC="${WINE_POGUE_SRC:-$HOME/src/wine-uwp}"
DOSBOX_X_POGUE_SRC="${DOSBOX_X_POGUE_SRC:-$HOME/src/dosbox-x-pogue}"
WAYDROID_POGUE_SRC="${WAYDROID_POGUE_SRC:-$HOME/src/waydroid-pogue}"
XENIA_POGUE_SRC="${XENIA_POGUE_SRC:-$HOME/src/xenia-pogue}"
XBOX_POGUE_SRC="${XBOX_POGUE_SRC:-$HOME/src/xbox-pogue}"
PSX_POGUE_SRC="${PSX_POGUE_SRC:-$HOME/src/psx-pogue}"
PS2_POGUE_SRC="${PS2_POGUE_SRC:-$HOME/src/ps2-pogue}"
PS3_POGUE_SRC="${PS3_POGUE_SRC:-$HOME/src/ps3-pogue}"
OUT="$REPO/dist/offline"
CACHE="$REPO/dist/offline-cache"
WINE_REPO=geoffwoollams/wine-pogue
POGUE_REPO=geoffwoollams/pogue
DL_REPO=geoffwoollams/pogue-data
WAYDROID_REPO=geoffwoollams/waydroid-pogue
XENIA_REPO=geoffwoollams/xenia-pogue
XBOX_REPO=geoffwoollams/xbox-pogue
RUNNER_ASSET=wine-pogue-x86_64.tar.xz
# the complete one in older releases, which goes before that name (src/runtime.rs, old_assets)
OLD_RUNNER_ASSETS="wine-pogue-runner-gecko-x86_64.tar.xz wine-pogue-runner-x86_64.tar.xz"
die() { echo "error: $*" >&2; exit 1; }
say() { echo "==> $*"; }

POGUE_FILE= RUNNER_FILE= PS2_FILES=
while [ $# -gt 0 ]; do
    case "$1" in
        --pogue) POGUE_FILE="$(realpath "${2:?}")"; shift 2 ;;
        --runner) RUNNER_FILE="$(realpath "${2:?}")"; shift 2 ;;
        --console-files)
            [[ "${2:-}" = ps2=?* ]] && [ -d "${2#ps2=}" ] || die "--console-files needs ps2=FOLDER"
            PS2_FILES="$(realpath "${2#ps2=}")"; shift 2 ;;
        -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option $1 (see --help)" ;;
    esac
done
for c in curl python3 xz tar sha256sum; do command -v "$c" >/dev/null || die "$c is needed"; done
[ -f "$WINE_POGUE_SRC/scripts/uwptool.py" ] || die "no wine-pogue checkout in $WINE_POGUE_SRC (set WINE_POGUE_SRC)"

sha() { sha256sum "$1" | cut -d' ' -f1; }
# api PATH: GitHub's API (gh's login when there is one: no rate limit)
api() { if command -v gh >/dev/null && gh auth status >/dev/null 2>&1; then gh api "$1"; else curl -fsSL "https://api.github.com/$1"; fi; }
# cached SHA256 URL...: the file with this checksum in the cache, downloaded from the first address that gives it
cached() {
    local want=$1 url; shift
    local f="$CACHE/sha256/$want"
    [ -f "$f" ] && [ "$(sha "$f")" = "$want" ] && return 0
    for url in "$@"; do
        curl -fsSL --retry 3 -o "$f.part" "$url" && [ "$(sha "$f.part")" = "$want" ] && { mv "$f.part" "$f"; return 0; }
        echo "    $url: not available or not the right file" >&2
    done
    rm -f "$f.part"
    return 1
}
# take SHA256 FILE: a local copy of the file with this checksum, into the cache (a hard link when it can be)
take() { [ -f "$2" ] && [ "$(sha "$2")" = "$1" ] && { [ -f "$CACHE/sha256/$1" ] || ln -f "$2" "$CACHE/sha256/$1" 2>/dev/null || cp "$2" "$CACHE/sha256/$1"; }; }
# data_file NAME OUT: a list from pogue-data, or from its second copy when that can't be had
data_file() {
    curl -fsSL "https://raw.githubusercontent.com/$DL_REPO/main/$1" -o "$2" ||
        curl -fsSL "https://raw.githubusercontent.com/$POGUE_REPO/main/backup/$1" -o "$2"
}

# only the newest installer is kept
rm -rf "$OUT"
mkdir -p "$OUT" "$CACHE/sha256"
STAGE="$CACHE/stage"
rm -rf "$STAGE"
mkdir -p "$STAGE/files"
WORK="$CACHE/work"
rm -rf "$WORK"; mkdir -p "$WORK"
trap 'rm -rf "$STAGE" "$WORK"' EXIT

# ---- wine-pogue's runner
if [ -n "$RUNNER_FILE" ]; then
    top="$(tar -tJf "$RUNNER_FILE" 2>/dev/null | head -1 || true)"; top="${top%%/*}"
    [[ "$top" =~ ^wine-(.+-(pogue|uwp)[0-9]+)(-gecko)?$ ]] || die "$RUNNER_FILE doesn't hold a wine-<tag> folder"
    TAG="${BASH_REMATCH[1]}"
    RUNNER_SHA="$(sha "$RUNNER_FILE")"
    take "$RUNNER_SHA" "$RUNNER_FILE"
    say "wine-pogue $TAG: $RUNNER_FILE"
else
    api "repos/$WINE_REPO/releases/latest" > "$WORK/wine.json" || die "couldn't read wine-pogue's latest release"
    TAG="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["tag_name"])' "$WORK/wine.json")"
    base="https://github.com/$WINE_REPO/releases/download/$TAG"
    RUNNER_ASSET="$(python3 -I -c 'import json, sys; have = [a["name"] for a in json.load(open(sys.argv[1]))["assets"]]; print(next((n for n in sys.argv[2:] if n in have), sys.argv[-1]))' "$WORK/wine.json" $OLD_RUNNER_ASSETS "$RUNNER_ASSET")"
    RUNNER_SHA="$(curl -fsSL "$base/$RUNNER_ASSET.sha256" | cut -d' ' -f1)"
    [[ "$RUNNER_SHA" =~ ^[0-9a-f]{64}$ ]] || die "couldn't read $RUNNER_ASSET.sha256 of $TAG"
    if take "$RUNNER_SHA" "$WINE_POGUE_SRC/dist/$TAG/$RUNNER_ASSET" || take "$RUNNER_SHA" "$WINE_POGUE_SRC/dist/$RUNNER_ASSET"; then
        say "wine-pogue $TAG: wine-pogue's dist/ (the published file)"
    else
        say "wine-pogue $TAG: downloading $RUNNER_ASSET"
        cached "$RUNNER_SHA" "$base/$RUNNER_ASSET" || die "couldn't download $RUNNER_ASSET"
    fi
fi
ln "$CACHE/sha256/$RUNNER_SHA" "$STAGE/$RUNNER_ASSET"
# the Electron it has (its marker's "web electron <version>" line), so the same one isn't packed twice
RUNNER_ELECTRON="$(tar -xJOf "$CACHE/sha256/$RUNNER_SHA" --wildcards '*/share/wine/uwp/runner' | sed -n 's/^web electron //p')"

# ---- Pogue
version_of() { "$1" --version 2>/dev/null | sed -n 's/^pogue //p'; }
newer() { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]; }
if [ -z "$POGUE_FILE" ]; then
    api "repos/$POGUE_REPO/releases/latest" > "$WORK/pogue.json" || die "couldn't read Pogue's latest release"
    ptag="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["tag_name"])' "$WORK/pogue.json")"
    app="$REPO/app/pogue-x86_64"
    [ -x "$app" ] || app="$HOME/src/wine-uwp-gui/app/pogue-x86_64"
    if [ -x "$app" ] && ! newer "${ptag#v}" "$(version_of "$app")"; then
        POGUE_FILE="$app"
    else
        psha="$(curl -fsSL "https://github.com/$POGUE_REPO/releases/download/$ptag/pogue-x86_64.sha256" | cut -d' ' -f1)"
        [[ "$psha" =~ ^[0-9a-f]{64}$ ]] || die "couldn't read pogue-x86_64.sha256 of $ptag"
        take "$psha" "$REPO/dist/pogue-x86_64" ||
            cached "$psha" "https://github.com/$POGUE_REPO/releases/download/$ptag/pogue-x86_64" || die "couldn't download Pogue $ptag"
        POGUE_FILE="$CACHE/sha256/$psha"
        chmod 755 "$POGUE_FILE"
    fi
fi
POGUE_VERSION="$(version_of "$POGUE_FILE")"
[ -n "$POGUE_VERSION" ] || die "$POGUE_FILE doesn't say its version"
say "Pogue $POGUE_VERSION: $POGUE_FILE"
cp "$POGUE_FILE" "$STAGE/pogue-x86_64"
chmod 755 "$STAGE/pogue-x86_64"

# ---- wine-pogue's downloads: downloads.txt as published (what players' wine-pogue reads) and uwptool.py's built-in ones
say "wine-pogue's downloads (frameworks, CoreCLR, Windows 3.x runtimes, DOSBox-X, OpenH264)"
data_file downloads.txt "$WORK/downloads.txt" ||
    die "couldn't fetch downloads.txt"
cp "$WORK/downloads.txt" "$STAGE/downloads.txt"
# our own builds (DOSBox-X) from the checkouts' dist/ when they are the published ones
DOSBOX_X_TAG="$(awk '$1 == "dosbox-x" { print $2 }' "$WORK/downloads.txt")"
for f in "$WINE_POGUE_SRC"/dist/*.tar.xz "$DOSBOX_X_POGUE_SRC/dist/$DOSBOX_X_TAG"/*.tar.xz; do
    [ -f "$f" ] || continue
    s="$(sha "$f")"
    grep -q " $s " "$WORK/downloads.txt" && take "$s" "$f"
done
python3 -I - "$WINE_POGUE_SRC/scripts" "$WORK/downloads.txt" "$CACHE/sha256" "$RUNNER_ELECTRON" "$REPO/src/arcade" <<'EOF' || die "some of wine-pogue's downloads couldn't be had"
import hashlib, os, sys
sys.path[:0] = [sys.argv[1], sys.argv[5]]
os.environ["WINE_NO_RUNTIME_DOWNLOADS"] = "1"   # no list but the one given
import desk_tool, uwptool
want = {}   # sha256 -> (name, [(url, member)])
published = uwptool.parse_downloads(open(sys.argv[2]).read())
for e in published:
    if e["name"].startswith("electron/"):
        continue   # below: only this processor's, and only when the runner hasn't got it
    if e["name"] == "dosbox-x/arm64":
        continue   # the installer is for x86-64 computers
    want.setdefault(e["sha256"], (e["name"], []))[1].extend(e["sources"])
# the same table that a computer in arcade mode goes by (src/arcade/desk_tool.py)
uwptool._downloads = published
for name, version, sha256, sources in desk_tool.table(uwptool):
    if name.endswith("/arm64"):
        continue
    want.setdefault(sha256, (name, []))[1].extend(sources)
electron = [(e["version"], e["sha256"], e["sources"]) for e in published if e["name"] == "electron/x64"]
if not electron:
    version, url, sha256 = uwptool.ELECTRON_DOWNLOADS["x64"]
    electron = [(version, sha256, [(url, None)])]
for version, sha256, sources in electron:
    if version != sys.argv[4]:
        want.setdefault(sha256, ("electron/x64", []))[1].extend(sources)

def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()

missing = []
for sha256, (name, sources) in sorted(want.items(), key=lambda i: i[1][0]):
    out = os.path.join(sys.argv[3], sha256)
    if os.path.exists(out) and digest(out) == sha256:
        continue
    print("    " + name, flush=True)
    for url, member in sources:
        try:
            uwptool.fetch_source(url, member, out + ".part")
            if digest(out + ".part") == sha256:
                os.replace(out + ".part", out)
                break
            print("      %s: not the right file" % url)
        except Exception as e:
            print("      %s: %s" % (url, e))
    else:
        missing.append(name)
    if os.path.exists(out + ".part"):
        os.remove(out + ".part")
for name in missing:
    print("error: no source gave " + name, file=sys.stderr)
with open(os.path.join(sys.argv[3], "..", "downloads.list"), "w") as f:
    f.write("".join(s + "\n" for s in want))
sys.exit(1 if missing else 0)
EOF
while read -r s; do ln "$CACHE/sha256/$s" "$STAGE/files/$s"; done < "$CACHE/downloads.list"

# ---- the known games list and its pictures
say "The known games list and its pictures"
data_file knownapps.json "$STAGE/knownapps.json" ||
    die "couldn't fetch knownapps.json"
python3 -I - "$STAGE/knownapps.json" > "$WORK/art" <<'EOF'
import json, re, sys
seen = set()
def walk(o):
    if isinstance(o, dict):
        sha, f = str(o.get("sha256", "")).strip().lower(), o.get("file")
        if isinstance(f, str) and re.fullmatch(r"[0-9a-f]{64}", sha) and ".." not in f and sha not in seen:
            seen.add(sha)
            print(sha, f)
        for v in o.values():
            walk(v)
    elif isinstance(o, list):
        for v in o:
            walk(v)
walk(json.load(open(sys.argv[1])))
EOF
# what isn't in the cache yet comes from the repository's archive in one download, then one by one
art_missing() { local s f; while read -r s f; do [ -f "$CACHE/sha256/$s" ] || return 0; done < "$WORK/art"; return 1; }
if art_missing; then
    mkdir -p "$WORK/dl"
    curl -fsSL "https://codeload.github.com/$DL_REPO/tar.gz/refs/heads/main" | tar -xz -C "$WORK/dl" ||
        echo "    the repository's archive couldn't be had: one picture at a time"
    while read -r s f; do take "$s" "$(echo "$WORK"/dl/*/"$f")" || true; done < "$WORK/art"
    rm -rf "$WORK/dl"
fi
n=0
while read -r s f; do
    # (the pictures are in pogue-data only: without one its game just has none from the list)
    cached "$s" "https://raw.githubusercontent.com/$DL_REPO/main/$f" || { echo "    left out: couldn't download $f" >&2; continue; }
    ln "$CACHE/sha256/$s" "$STAGE/files/$s" 2>/dev/null || true   # a picture shared with a download
    n=$((n + 1))
done < "$WORK/art"
echo "    $n pictures"

# ---- the CJK font, as src/ui/fonts.rs downloads it (its address and checksum read from there, so they follow it)
say "The CJK font"
FONTS_RS="$REPO/src/ui/fonts.rs"
CJK_FILE="$(sed -n 's/^const CJK_FILE: &str = "\([^"/]*\)";.*/\1/p' "$FONTS_RS")"
CJK_SHA="$(sed -n 's/^pub const CJK_SHA256: &str = "\([0-9a-f]\{64\}\)";.*/\1/p' "$FONTS_RS")"
mapfile -t CJK_URLS < <(grep '^pub const CJK_URLS' "$FONTS_RS" | grep -o 'https://[^"]*')
[ -n "$CJK_FILE" ] && [ -n "$CJK_SHA" ] && [ ${#CJK_URLS[@]} -gt 0 ] || die "couldn't read the CJK font's address from $FONTS_RS"
# the system's copy or Pogue's download when it is the same file (Debian/Ubuntu's fonts-noto-cjk is)
for f in /usr/share/fonts/opentype/noto/"$CJK_FILE" /usr/share/fonts/*/*/"$CJK_FILE" "${XDG_DATA_HOME:-$HOME/.local/share}/pogue/fonts/$CJK_FILE"; do
    take "$CJK_SHA" "$f" && break
done
cached "$CJK_SHA" "${CJK_URLS[@]}" || die "couldn't download the CJK font"
mkdir -p "$STAGE/fonts"
ln "$CACHE/sha256/$CJK_SHA" "$STAGE/fonts/$CJK_FILE"
echo "    $CJK_FILE"

# ---- what Android, Xbox and PlayStation games run on, as src/android.rs and src/consoles.rs download it: every line's file
# of their lists
runner_downloads() { # <folder in the payload> <list> <checkout> <repository> [optional: it may not be out yet]
    local dir="$STAGE/$1" list="$STAGE/$1/$2" src="$3" n=0 name version s _min urls
    mkdir -p "$dir"
    if [ -f "$src/$2" ]; then
        cp "$src/$2" "$list"
    else
        curl -fsSL "https://raw.githubusercontent.com/$4/main/$2" -o "$list" || [ -n "${5:-}" ] || die "couldn't fetch $2"
    fi
    # pogue-data's versions of the game patches count over the list's own, as in src/consoles.rs
    [ -f "$WORK/downloads_patches.txt" ] && { echo; sed -n "s#^$1/\([^[:space:]]*patches[[:space:]]\)#\1#p" "$WORK/downloads_patches.txt"; } >> "$list"
    # (without its program, the rest of a list is no use)
    if [ -n "${5:-}" ] && ! grep -qsE '^runtime[[:space:]]' "$list"; then
        rm -rf "$dir"
        echo "    nothing is out yet: left out"
        return
    fi
    while read -r name version s _min urls; do
        case "$name" in ''|\#*|*/arm64) continue ;; esac   # (the installer is for x86-64 computers)
        # (of a name the last line counts: what an earlier one names isn't needed)
        [ "$(awk -v n="$name" '$1 == n { s = $3 } END { print s }' "$list")" = "$s" ] || continue
        [[ "$s" =~ ^[0-9a-f]{64}$ ]] || die "$2: $name $version has no checksum"
        read -ra urls <<< "$urls"
        # the checkout's own build of it, under the name its address ends in
        take "$s" "$src/dist/$version/${urls[0]##*/}" || cached "$s" "${urls[@]}" || die "couldn't get $name $version"
        [ -e "$dir/$s" ] || ln "$CACHE/sha256/$s" "$dir/$s"
        n=$((n + 1))
    done < "$list"
    [ "$n" -gt 0 ] || die "$2 lists nothing"
    echo "    $n files"
}
data_file downloads_patches.txt "$WORK/downloads_patches.txt" ||
    rm -f "$WORK/downloads_patches.txt"   # (not there yet: the lists' own versions)
say "What Android games run on (Android, the ARM translators)"
runner_downloads android downloads_waydroid.txt "$WAYDROID_POGUE_SRC" "$WAYDROID_REPO"
say "What Xbox 360 games run on (xenia-pogue, the game patches)"
runner_downloads xbox360 downloads_xenia.txt "$XENIA_POGUE_SRC" "$XENIA_REPO"
say "What original Xbox games run on (xbox-pogue)"
runner_downloads xbox downloads_xbox.txt "$XBOX_POGUE_SRC" "$XBOX_REPO" optional
say "What PlayStation games run on (psx-pogue)"
runner_downloads psx downloads_psx.txt "$PSX_POGUE_SRC" geoffwoollams/psx-pogue optional
say "What PlayStation 2 games run on (ps2-pogue, the game patches)"
runner_downloads ps2 downloads_ps2.txt "$PS2_POGUE_SRC" geoffwoollams/ps2-pogue optional
say "What PlayStation 3 games run on (ps3-pogue, the console's own software, RPCS3's settings and patches)"
runner_downloads ps3 downloads_ps3.txt "$PS3_POGUE_SRC" geoffwoollams/ps3-pogue optional
say "What the other consoles' games, adventures, Flash and Linux games run on"
for r in "gamecube downloads_gamecube.txt dolphin" "psp downloads_psp.txt ppsspp" "dreamcast downloads_dreamcast.txt flycast" "nds downloads_nds.txt melonds" \
        "cartridge downloads_retro.txt retro" "adventure downloads_scummvm.txt scummvm" "flash downloads_ruffle.txt ruffle" "linux downloads_linux.txt linux"; do
    read -r key list name <<< "$r"
    echo "  $name-pogue"
    runner_downloads "$key" "$list" "$HOME/src/$name-pogue" "geoffwoollams/$name-pogue" optional
done
say "The other runners for Windows games"
mkdir -p "$WORK/runners"
cp "$REPO/src/runners.txt" "$WORK/runners/downloads_runners.txt"
runner_downloads wine-runners downloads_runners.txt "$WORK/runners" "$DL_REPO"
if [ -n "$PS2_FILES" ]; then
    say "Your own PlayStation 2 files"
    mkdir -p "$STAGE/ps2/own"
    n=0
    for f in "$PS2_FILES"/*; do
        [ -f "$f" ] || continue
        cp "$f" "$STAGE/ps2/own/"
        n=$((n + 1))
    done
    [ "$n" -gt 0 ] || die "$PS2_FILES has no files"
    echo "    $n files"
fi
# (src/ps3.rs reads them under these names when it can't fetch newer ones; they change too often for a checksum, and games
# run without them)
# (not what the list has an entry for: src/ps3.rs)
live() { # <name in the list> <address>
    [ -d "$STAGE/ps3" ] && ! grep -qE "^$1[[:space:]]" "$STAGE/ps3/downloads_ps3.txt" || return 0
    curl -fsSL "$2" -o "$STAGE/ps3/live-$1.json" || rm -f "$STAGE/ps3/live-$1.json"
}
live settings "https://api.rpcs3.net/config/?api=v1"
live patches "https://rpcs3.net/compatibility?patch&api=v1&v=1.2"

# ---- the installer: the header with the payload's checksum written in once the payload is
F="$OUT/PogueOffline.sh"
cat > "$F" <<EOF
#!/bin/bash
# Pogue offline installer: Pogue $POGUE_VERSION and wine-pogue $TAG, with everything
# they download (frameworks, runtimes, DOSBox-X, the known games list and pictures, the CJK font, what every kind of game runs on). Made $(date -u +%Y-%m-%d) by Pogue's
# scripts/make-offline.sh for its maker's own computers: never share or publish it.
POGUE_VERSION=$POGUE_VERSION
WINE_TAG=$TAG
RUNNER_ASSET=$RUNNER_ASSET
PAYLOAD_SHA256=$(printf '0%.0s' {1..64})
EOF
cat >> "$F" <<'EOF'
set -euo pipefail
SELF="$(readlink -f "$0")"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}"
P="$DATA/pogue"
die() { echo "error: $*" >&2; exit 1; }
usage() {
    cat <<EOT
Sets up Pogue $POGUE_VERSION and wine-pogue $WINE_TAG on this computer without the internet, the same as a normal
install that has downloaded everything: Pogue with its menu entry, the wine-pogue runner, the
frameworks, runtimes, DOSBox-X, the known games list and pictures and what every other kind of game runs on, each where Pogue
and wine-pogue keep their downloads. Pogue and wine-pogue update as usual once there is internet. Brings any older
install up to date; never installs an older Pogue or wine-pogue than the one installed.

Usage: $(basename "$0") [--check] [--no-start] [--help]
  --check      only check this file is whole, and say what it would do
  --no-start   don't start Pogue after a first install
EOT
}
CHECK=0 START=1
for a in "$@"; do
    case "$a" in
        --check) CHECK=1 ;;
        --no-start) START=0 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
done
for c in tail awk xz tar sha256sum sort python3; do command -v "$c" >/dev/null || die "$c is needed"; done
payload() { tail -n +"$(awk '/^__PAYLOAD_BELOW__$/ { print NR + 1; exit }' "$SELF")" "$SELF"; }
# a version that sorts: Pogue's "0.7.0"; wine-pogue's "12.0-rc2-pogue18" (a release candidate before the release),
# "11.22-uwp6" before the rename
newer() { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1)" = "$1" ]; }
wine_key() {
    local t="$1" n wine rc a b c
    case "$t" in *-pogue*) n="${t##*-pogue}" wine="${t%-pogue*}" ;; *-uwp*) n="${t##*-uwp}" wine="${t%-uwp*}" ;; *) n=0 wine="$t" ;; esac
    case "$wine" in *-rc*) rc="${wine##*-rc}" wine="${wine%-rc*}" ;; *) rc=99999 ;; esac
    IFS=. read -r a b c _ <<< "$wine"
    echo "${a:-0}.${b:-0}.${c:-0}.$rc.${n%%.*}"
}

echo "Checking the installer ..."
[ "$(payload | sha256sum | cut -d' ' -f1)" = "$PAYLOAD_SHA256" ] || die "this file is damaged or incomplete (its SHA-256 doesn't match): copy it again"
echo "  whole: Pogue $POGUE_VERSION, wine-pogue $WINE_TAG"

# never an older version than the one here (Pogue before 0.5 was wine-uwp-gui, in folders of that name)
refuse=
for exe in "$P/bin/pogue" "$DATA/wine-uwp-gui/bin/wine-uwp-gui"; do
    [ -x "$exe" ] || continue
    have="$("$exe" --version 2>/dev/null | sed -n 's/^\(pogue\|wine-uwp-gui\) //p')"
    if [ -n "$have" ] && newer "$have" "$POGUE_VERSION"; then
        refuse+="  Pogue $have is installed, newer than this installer's $POGUE_VERSION"$'\n'
    fi
done
for d in "$P"/runners/wine-pogue "$P"/runners/gecko "$P"/runners/normal "$P"/runners/64only; do
    have="$(cat "$d/INSTALLED_TAG" 2>/dev/null || true)"
    if [ -n "$have" ] && newer "$(wine_key "$have")" "$(wine_key "$WINE_TAG")"; then
        refuse+="  wine-pogue $have is installed ($(basename "$d") runner), newer than this installer's $WINE_TAG"$'\n'
    fi
done
[ -z "$refuse" ] || { printf '%s' "$refuse" >&2; die "not installing older versions: make a new offline installer (scripts/make-offline.sh)"; }
# the runners this one replaces: the one here unless it is this version, and those of older releases (none is newer,
# checked above)
R="$P/runners/wine-pogue"
runner_ok() { [ -x "$R/bin/wine" ] && [ "$(cat "$R/INSTALLED_TAG" 2>/dev/null)" = "$WINE_TAG" ]; }
replace=()
runner_ok || replace+=("$R")
for d in "$P"/runners/gecko "$P"/runners/normal "$P"/runners/64only; do
    have="$(cat "$d/INSTALLED_TAG" 2>/dev/null || true)"
    if [ -n "$have" ]; then replace+=("$d"); fi
done
for d in "${replace[@]}"; do
    if pgrep -f "$d/" >/dev/null 2>&1; then die "a game is running on wine-pogue's $(basename "$d") runner: close it, then run this again"; fi
done
if [ "$CHECK" = 1 ]; then
    if runner_ok; then echo "  wine-pogue $WINE_TAG is installed"; else echo "  would install wine-pogue $WINE_TAG"; fi
    for d in "${replace[@]}"; do [ "$d" = "$R" ] || echo "  would remove the $(basename "$d") runner, $(cat "$d/INSTALLED_TAG")"; done
    echo "  would install Pogue $POGUE_VERSION and put the frameworks, runtimes and known games where Pogue keeps them"
    exit 0
fi

mkdir -p "$DATA"
T="$DATA/.pogue-offline.$$"
trap 'rm -rf "${T:?}"' EXIT
mkdir "$T"
echo "Unpacking ..."
payload | xz -dc | tar -x -C "$T" --no-same-owner || die "couldn't unpack the installer (is there room in $DATA?)"

# Pogue: into ~/.local/share/pogue/bin with its menu entry, icon and file types, as its first start does (an install from
# before 0.5 moves to the new folders first)
fresh=1
[ -e "$P/bin/pogue" ] && fresh=0
"$T/pogue-x86_64" --install-self >/dev/null || die "Pogue couldn't install itself"
echo "  Pogue $POGUE_VERSION is installed: $P/bin/pogue"
# the CJK font, where Pogue downloads it for Chinese, Japanese and Korean (ui/fonts.rs), unless one is there
for f in "$T"/fonts/*; do
    [ -f "$f" ] || continue
    if [ ! -e "$P/fonts/${f##*/}" ]; then
        mkdir -p "$P/fonts"
        cp "$f" "$P/fonts/${f##*/}.part" && mv "$P/fonts/${f##*/}.part" "$P/fonts/${f##*/}"
        echo "  the CJK font is in place: $P/fonts/${f##*/}"
    fi
done

# what Android, Xbox and PlayStation games run on, where Pogue looks before downloading it (android.rs, consoles.rs): the list last,
# once its files are there. What an earlier installer left there goes, and files Pogue has set up already are not put
# there again.
for list in android/downloads_waydroid.txt xbox360/downloads_xenia.txt xbox/downloads_xbox.txt \
        psx/downloads_psx.txt ps2/downloads_ps2.txt ps3/downloads_ps3.txt gamecube/downloads_gamecube.txt psp/downloads_psp.txt \
        dreamcast/downloads_dreamcast.txt nds/downloads_nds.txt cartridge/downloads_retro.txt adventure/downloads_scummvm.txt \
        flash/downloads_ruffle.txt linux/downloads_linux.txt wine-runners/downloads_runners.txt; do
    [ -f "$T/$list" ] || continue
    k="${list%%/*}" A="$CACHE/pogue/${list%%/*}"
    mkdir -p "$A"
    rm -f "$CACHE/pogue/$list"
    for f in "$A"/*; do
        [[ "${f##*/}" =~ ^[0-9a-f]{64}$ ]] && [ ! -e "$T/$k/${f##*/}" ] && rm -f "$f"
    done
    for f in "$T/$k"/*; do
        s="${f##*/}"
        [[ "$s" =~ ^[0-9a-f]{64}$ ]] || continue
        if [ ! -f "$A/$s" ] && ! grep -qs "$s" "$P/$k/installed.json"; then mv "$f" "$A/$s"; fi
    done
    for f in "$T/$k"/*.json; do
        [ -f "$f" ] && cp "$f" "$A/"
    done
    if [ -d "$T/$k/own" ]; then
        mkdir -p "$A/own"
        cp "$T/$k/own"/* "$A/own/"
    fi
    cp "$T/$list" "$CACHE/pogue/$list"
done
echo "  what every other kind of game runs on is in place: Pogue sets it up when it is chosen or the first game is added"

# the runner, as Pogue installs it (runtime.rs): one folder in runners/wine-pogue, its tag in INSTALLED_TAG
mkdir -p "$P/runners"
if runner_ok; then
    echo "  wine-pogue $WINE_TAG is installed already"
else
    echo "  installing wine-pogue $WINE_TAG ..."
    mkdir "$T/runner"
    tar -xJf "$T/$RUNNER_ASSET" -C "$T/runner" --no-same-owner
    tops=("$T"/runner/*)
    [ ${#tops[@]} = 1 ] && [ -x "${tops[0]}/bin/wine" ] && [ -f "${tops[0]}/share/wine/uwp/uwptool.py" ] ||
        die "$RUNNER_ASSET isn't a wine-pogue runner"
    echo "$WINE_TAG" > "${tops[0]}/INSTALLED_TAG"
    rm -rf "${P:?}/runners/.wine-pogue.old"
    if [ -d "$R" ]; then mv "$R" "$P/runners/.wine-pogue.old"; fi
    mv "${tops[0]}" "$R"
    rm -rf "${P:?}/runners/.wine-pogue.old"
fi
for d in "${replace[@]}"; do
    [ "$d" = "$R" ] && continue
    echo "  removing the $(basename "$d") runner, $(cat "$d/INSTALLED_TAG") (games start on wine-pogue $WINE_TAG)"
    rm -rf "${d:?}"
done

# the downloads, where Pogue and wine-pogue keep theirs; the frameworks, CoreCLR, OpenH264 and Electron by the runner's uwptool.py
echo "  putting the frameworks, runtimes and known games in place ..."
UWP_DATA="${UWP_DATA_DIR:-$DATA/wine-pogue}"
export POGUE_DATA="$P" RUNNER_TAG="$WINE_TAG" RUNNER_FILE="$T/$RUNNER_ASSET" RUNNER_SHA256
RUNNER_SHA256="$(sha256sum "$RUNNER_FILE" | cut -d' ' -f1)"
python3 -I - "$R/share/wine/uwp" "$T" "$UWP_DATA/frameworks" "$CACHE" > "$T/files.log" 2>&1 <<'PY' || { tail -20 "$T/files.log" >&2; die "couldn't put the downloads in place"; }
import json, os, re, shutil, sys, urllib.request
tool, t, store, cache = sys.argv[1:]
files = os.path.join(t, "files")

def put(sha256, dest, replace=False):
    src = os.path.join(files, sha256)
    if os.path.isfile(src) and (replace or not os.path.exists(dest)):
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        shutil.copyfile(src, dest + ".part")
        os.replace(dest + ".part", dest)

def newer(src, dest):
    return not os.path.exists(dest) or os.path.getmtime(src) > os.path.getmtime(dest)

# wine-pogue's list of downloads (fetched at most once a day), unless the one there is newer
dl = os.path.join(cache, "wine-pogue", "downloads.txt")
if newer(os.path.join(t, "downloads.txt"), dl) or not re.search(r"(?m)^[^# ]+ \S+ [0-9a-f]{64} ", open(dl).read()):
    os.makedirs(os.path.dirname(dl), exist_ok=True)
    shutil.copyfile(os.path.join(t, "downloads.txt"), dl)
# the Windows 3.x runtimes and DOSBox-X in Wine's download cache, under win16rt's names
sys.path.insert(0, tool)
import uwptool
for e in uwptool.parse_downloads(open(os.path.join(t, "downloads.txt")).read()):
    if e["name"] == "dosbox-x":
        put(e["sha256"], os.path.join(cache, "wine", "win16", "wine-pogue-%s.tar.xz" % e["version"]), True)
    elif "/" not in e["name"]:
        put(e["sha256"], os.path.join(cache, "wine", "win16", e["name"]), True)
# the known games list (unless the one there is newer) and its pictures, in Pogue's cache
known = os.path.join(cache, "pogue", "knownapps.json")
if newer(os.path.join(t, "knownapps.json"), known):
    os.makedirs(os.path.dirname(known), exist_ok=True)
    shutil.copyfile(os.path.join(t, "knownapps.json"), known)
def art(o):
    if isinstance(o, dict):
        sha = str(o.get("sha256", "")).strip().lower()
        if isinstance(o.get("file"), str) and re.fullmatch(r"[0-9a-f]{64}", sha):
            put(sha, os.path.join(cache, "pogue", "known-art", sha + ".png"))
        for v in o.values():
            art(v)
    elif isinstance(o, list):
        for v in o:
            art(v)
art(json.load(open(os.path.join(t, "knownapps.json"))))
# frameworks, CoreCLR, OpenH264 and Electron: uwptool's fetch-frameworks, from the copies here
def local(offers_of):
    def offers(*a):
        return [(v, s, [("file://" + urllib.request.pathname2url(os.path.join(files, s)), None)])
                for v, s, _ in offers_of(*a) if os.path.isfile(os.path.join(files, s))]
    return offers
for name in ("framework_offers", "clr_offers", "runtime_offers", "codec_offers", "electron_offers"):
    if hasattr(uwptool, name):   # (no Electron in 12.0-rc3-pogue19 and older)
        setattr(uwptool, name, local(getattr(uwptool, name)))
# as Pogue's own helper keeps what it downloads (src/arcade/desk_tool.py, src/given.rs): of each name one, by its SHA-256
given = os.path.join(cache, "pogue", "given")
kept_at = os.path.join(given, "kept.json")
def keep(all):
    os.makedirs(given, exist_ok=True)
    try:
        with open(kept_at, encoding="utf-8") as f:
            kept = json.load(f)
    except (OSError, ValueError):
        kept = {}
    for name, version, sha256, file in all:
        if not os.path.isfile(file):
            continue
        before = kept.get(name, {}).get("sha256")
        to = os.path.join(given, sha256)
        if not os.path.exists(to):
            try:
                os.link(file, to)
            except OSError:
                shutil.copyfile(file, to + ".part")
                os.replace(to + ".part", to)
        kept[name] = {"version": version, "sha256": sha256}
        if before and before not in [k["sha256"] for k in kept.values()] and os.path.exists(os.path.join(given, before)):
            os.remove(os.path.join(given, before))
    with open(kept_at + ".new", "w", encoding="utf-8") as f:
        json.dump(kept, f, indent=2)
    os.replace(kept_at + ".new", kept_at)
all = [("wine-pogue", os.environ["RUNNER_TAG"], os.environ["RUNNER_SHA256"], os.environ["RUNNER_FILE"])]
for name in sorted(uwptool.framework_names()):
    for arch in ("x64", "x86", "arm"):
        for version, sha256, _ in uwptool.framework_offers(name, arch)[:1]:
            all.append(("framework/%s/%s" % (name, arch), version, sha256, os.path.join(files, sha256)))
if hasattr(uwptool, "electron_offers"):
    for version, sha256, _ in uwptool.electron_offers("x64")[-1:]:
        all.append(("electron", version, sha256, os.path.join(files, sha256)))
# what was set up here before, and so wasn't laid beside its list above
data = os.environ["POGUE_DATA"]
for folder in sorted(os.listdir(t)):
    lists = [n for n in os.listdir(os.path.join(t, folder)) if re.fullmatch(r"downloads_\w+\.txt", n)] if os.path.isdir(os.path.join(t, folder)) else []
    try:
        with open(os.path.join(data, folder, "installed.json"), encoding="utf-8") as f:
            there = {p["sha256"] for p in json.load(f)["parts"].values()}
    except (OSError, ValueError, KeyError):
        continue
    for n in lists:
        for l in open(os.path.join(t, folder, n), encoding="utf-8"):
            p = l.split()
            if len(p) > 3 and p[0][:1] != "#" and p[2] in there:
                name = ("runner" if folder == "wine-runners" else folder) + "/" + p[0]
                all.append((name, p[1], p[2], os.path.join(t, folder, p[2])))
keep(all)
os.makedirs(store, exist_ok=True)
sys.exit(0 if uwptool.fetch_frameworks(store) else 1)
PY

# Pogue's first setup, as on its first start: its prefixes, the Windows 3.x runtimes and DOSBox-X, the frameworks
echo "  Pogue's first setup (its Wine prefixes, the Windows 3.x runtimes, DOSBox-X) ..."
"$P/bin/pogue" --fetch-frameworks > "$T/setup.log" 2>&1 || { tail -20 "$T/setup.log" >&2; die "Pogue's first setup failed"; }
echo "  $(grep -v '^ *[0-9.]*%$' "$T/setup.log" | tail -1)"

if [ "$fresh" = 1 ] && [ "$START" = 1 ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    echo "Done. Starting Pogue ..."
    POGUE_FIRST_START=1 setsid "$P/bin/pogue" < /dev/null > /dev/null 2>&1 &
else
    echo "Done. Pogue is in your applications menu (Games)."
fi
exit 0
__PAYLOAD_BELOW__
EOF
at="$(grep -bo "PAYLOAD_SHA256=0\{64\}" "$F" | head -1 | cut -d: -f1)"
[ -n "$at" ] || die "the installer's header has no checksum to fill in"
say "Packing (xz) ..."
payload_sha="$(tar -C "$STAGE" -cf - --owner=0 --group=0 --sort=name . | xz -T0 -3 | tee -a "$F" | sha256sum | cut -d' ' -f1)"
printf 'PAYLOAD_SHA256=%s' "$payload_sha" | dd of="$F" bs=1 seek="$at" conv=notrunc status=none
chmod 755 "$F"
"$F" --help >/dev/null
say "$F ($(du -h "$F" | cut -f1)): Pogue $POGUE_VERSION, wine-pogue $TAG. For your own computers only: never upload or share it."
