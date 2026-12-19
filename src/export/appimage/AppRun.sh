#!/bin/bash
# The start of a game's AppImage, made by Pogue's "Export as standalone". The image is read-only, so what a game changes
# is kept in a folder beside the AppImage, "<AppImage>.data" (in ~/.local/share/pogue-standalone/ when the AppImage is
# somewhere that can't be written to): prefix/ (saves, settings), game.conf (options, to edit) and logs/. The game's own
# files and Windows' stay in the image and are linked into the prefix. Then start.sh, inside the image, starts the game.
set -uo pipefail
APPDIR="${APPDIR:-$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")}"
self="${APPIMAGE:-$APPDIR/AppRun}"
die() { echo "error: $*" >&2; command -v notify-send >/dev/null && [ ! -t 2 ] && notify-send "$(basename "$self")" "$*"; exit 1; }
case "${1:-}" in -h|--help) exec "$APPDIR/start.sh" --help ;; esac
source "$APPDIR/.pogue-appimage" || die "the AppImage is incomplete"

data="${APPIMAGE:-$APPDIR}.data"
if [ ! -d "$data" ]; then
    other="${XDG_DATA_HOME:-$HOME/.local/share}/pogue-standalone/$(basename "${APPIMAGE:-$APPDIR}")"
    if [ -d "$other" ] || [ ! -w "$(dirname "$data")" ]; then data="$other"; fi
fi
mkdir -p "$data" || die "can't make $data"

# one start at a time sets the folder up; a second one while the game runs leaves the first one's links alone
alone=1
if command -v flock >/dev/null; then
    exec 9>"$data/.lock"
    flock -n -x 9 || { alone=0; flock -s 9; }
fi
image="$APPDIR/prefix"
prefix="$data/prefix"
game="drive_c/UWP/$PACKAGE"
# Lays the image's folder $1 (below prefix/) out at $2. Windows' and the programs' own files, nearly all of the size, are
# only read: they stay in the image, linked through .image. Everything else is copied, to be written to.
lay_out() {
    local from="$1" to="$2" skip=() top e
    mkdir -p "$to" && cp -rs "$data/.image/prefix/$from/." "$to/" || return 1
    case "$from" in
        .) top=("./drive_c/windows/" "./drive_c/Program Files*/") ;;
        *) top=("./") ;;
    esac
    for t in "${top[@]}"; do
        for e in dll exe drv sys cpl ocx acm ax ds tlb nls mui mun msstyles winmd msi orig ttf ttc fon; do
            skip+=(--exclude="$t*.$e")
        done
    done
    # tar puts a real file where the link was
    tar -C "$image/$from" --anchored --wildcards-match-slash --ignore-case "${skip[@]}" -cf - . | tar -C "$to" -xf - || return 1
    chmod -R u+w "$to"
}
if [ $alone = 1 ]; then
    # the image is mounted somewhere else each time: its files are linked through one link that follows it
    ln -sfn "$APPDIR" "$data/.image" || die "$data is on a drive without links: move the AppImage elsewhere"
    # which export the prefix was laid out from, and where (the links name the data folder)
    stamp="$STAMP $data"
    if [ ! -d "$prefix" ]; then
        echo "Setting up $data (first start)"
        rm -rf "$data/prefix.new"
        lay_out . "$data/prefix.new" || die "couldn't set up the prefix in $data (is the disk full?)"
        rm -rf "${data:?}/prefix.new/$game"
        mv "$data/prefix.new" "$prefix" || die "couldn't set up $prefix"
        echo "$stamp" > "$data/.stamp"
    elif [ "$(cat "$data/.stamp" 2>/dev/null)" != "$stamp" ]; then
        # a newer export of the game, or a moved folder: Windows and the machine's registry come from the image again,
        # the player's files and registry stay
        echo "Updating the prefix"
        for t in windows "Program Files" "Program Files (x86)" "Program Files (Arm)"; do
            if [ -d "$image/drive_c/$t" ]; then
                rm -rf "${prefix:?}/drive_c/$t"
                lay_out "drive_c/$t" "$prefix/drive_c/$t" || die "couldn't update $prefix"
            fi
        done
        cp -f "$image/system.reg" "$image/userdef.reg" "$prefix/"
        chmod u+w "$prefix/system.reg" "$prefix/userdef.reg"
        echo "$stamp" > "$data/.stamp"
    fi
    for f in game.conf gamerpic.png skin.png icon.png; do
        if [ -f "$APPDIR/$f" ] && [ ! -e "$data/$f" ]; then
            cp "$APPDIR/$f" "$data/$f" && chmod u+w "$data/$f"
        fi
    done
    mkdir -p "$prefix/$game"
    find "$prefix/$game" -mindepth 1 -maxdepth 1 -type l -delete
    (
        shopt -s dotglob nullglob
        for f in "$image/$game"/*; do
            n="${f##*/}"
            [ -e "$prefix/$game/$n" ] || ln -s "$data/.image/prefix/$game/$n" "$prefix/$game/$n"
        done
    )
    command -v flock >/dev/null && flock -s 9
fi
export POGUE_DATA="$data" POGUE_APPIMAGE="$self"
exec "$APPDIR/start.sh" "$@"
