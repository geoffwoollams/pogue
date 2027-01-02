#!/bin/bash
# Starts this game: a standalone copy made by Pogue's "Export as standalone". Everything it needs is in this folder
# (Wine in wine-pogue/, the game, its saves and settings in prefix/), so the folder can be moved or copied as it is to
# another computer of the same kind (x86-64 or ARM64, as the Wine in it is). Options are in game.conf next to this script.
#
# Usage: ./start.sh [FILE|LINK]      start the game; a file or link given is opened in it (as a file type or link does)
#        ./start.sh --kill           stop the game and everything Wine runs for it
#        ./start.sh --add-launcher   add it to the applications menu (pointing at this folder; run again after a move)
#        ./start.sh --remove-launcher
#
# Each run is logged to logs/ (the last 8 are kept), with the crash backtrace next to it when there is one.
# Needs a Vulkan graphics driver and glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36 or anything newer).
set -uo pipefail
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
die() { echo "error: $*" >&2; exit 1; }
# where the game's prefix, game.conf and logs are: this folder, or for an AppImage (read-only) the one its AppRun made
DATA="${POGUE_DATA:-$HERE}"
LAUNCH="${POGUE_APPIMAGE:-$HERE/start.sh}"
unset POGUE_DATA POGUE_APPIMAGE
[ -f "$DATA/game.conf" ] || die "game.conf is missing from $DATA"
[ -x "$HERE/wine-pogue/bin/wine" ] || die "Wine is missing from $HERE/wine-pogue"
# its Wine is for one kind of computer: the one it was exported on
for kind in x86_64 aarch64; do
    [ ! -d "$HERE/wine-pogue/lib/wine/$kind-unix" ] || [ "$(uname -m)" = "$kind" ] ||
        die "this copy was made for $kind computers, and this one is $(uname -m): export the game again with Pogue on this kind of computer"
done

export WINEPREFIX="$DATA/prefix" WINEARCH=win64
export PATH="$HERE/wine-pogue/bin:$PATH"
PREFIX="$WINEPREFIX"
export WINEDLLOVERRIDES="mscoree=d;dxgi=n;d3d11=n;d3d10core=n;d3d12=n;d3d12core=n;windows.storage=n"
# web pages in the game are shown with the Wine's Electron (Wine Gecko in an older one): without either, no HTML engine
WEB_OFF=";mshtml=d"
for d in electron gecko; do [ ! -d "$HERE/wine-pogue/share/wine/$d" ] || WEB_OFF=""; done
WINEDLLOVERRIDES="$WINEDLLOVERRIDES$WEB_OFF"
export WINEDEBUG="${WINEDEBUG:-err+all,fixme-all}"   # errors only: set WINEDEBUG for more
export DXVK_LOG_LEVEL="${DXVK_LOG_LEVEL:-warn}" DXVK_LOG_PATH="$DATA/logs"

WINE_USER=player GAMERTAG="" GAMERPIC="" MC_SKIN="" MC_SKIN_MODEL="" XBL_DENY="" WINDOWED=0 FPS_HUD=0 OFFLINE=0 BLOCK_NET=0 LOCAL_NET=0 INTERNET_ONLY=0 BLOCK_ADS=0 PHONE="" POINTER=idle MANGOHUD=0 GAMEMODE=0 DLC=() PACKAGE="" EXE="" TITLE=""
KIND="" WORKDIR="" DISC="" SHUTDOWN_FILE=0 DOTNET=0 NATIVE=0 ARGS=()
source "$DATA/game.conf" || die "game.conf has an error"
[ -n "$PACKAGE" ] && [ -n "$EXE" ] || die "game.conf lacks PACKAGE or EXE (its last section)"
[[ "$WINE_USER" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || die "WINE_USER in game.conf is letters, digits, dots, dashes and underscores (got '$WINE_USER')"
# KIND=game: a Windows, Windows 3.x or DOS game, or a whole Windows (EXE is a path below this folder). Else a Store app.
if [ "$KIND" = game ]; then
    APP="$HERE/$WORKDIR"
    export WINEDLLOVERRIDES="winemenubuilder.exe=d;mscoree=d$WEB_OFF"
    # a .NET game, with Wine Mono in the prefix or a .NET of its own, needs Wine's mscoree.dll to be there
    [ "$DOTNET" != 1 ] || WINEDLLOVERRIDES="winemenubuilder.exe=d$WEB_OFF"
    export UWP_DATA_DIR="$HERE/wine-data"   # where wine-pogue finds the DOSBox-X in this folder
    [ -e "$HERE/$EXE" ] || die "the game's program is missing: $HERE/$EXE"
else
    APP="$PREFIX/drive_c/UWP/$PACKAGE"
fi
[ -d "$APP" ] || die "the game's files are missing: $APP"

launcher_id() { echo "uwp-standalone-$PACKAGE-$(printf '%s' "${LAUNCH%/start.sh}" | cksum | cut -d' ' -f1)"; }
desktop_quote() { local v="${1//\\/\\\\}"; v="${v//\"/\\\"}"; v="${v//\$/\\\$}"; v="${v//\`/\\\`}"; printf '"%s"' "$v"; }
case "${1:-}" in
    --kill)
        # the start.sh running the game cleans the registry up as it exits
        wineserver -k
        exit 0
        ;;
    --add-launcher)
        apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
        exe_name="${EXE//\\//}"; exe_name="${exe_name##*/}"
        mkdir -p "$apps"
        {
            echo "[Desktop Entry]"
            echo "Type=Application"
            echo "Name=${TITLE:-$PACKAGE}"
            echo "Comment=${TITLE:-$PACKAGE} (standalone, from ${LAUNCH%/start.sh})"
            # (a single % in an Exec line begins a field code)
            echo "Exec=$(desktop_quote "${LAUNCH//\%/%%}")"
            [ -f "$DATA/icon.png" ] && echo "Icon=$DATA/icon.png"
            echo "Terminal=false"
            echo "Categories=Game;"
            echo "StartupWMClass=${exe_name,,}"
        } > "$apps/$(launcher_id).desktop"
        chmod +x "$apps/$(launcher_id).desktop"
        command -v update-desktop-database >/dev/null && update-desktop-database "$apps" >/dev/null 2>&1
        echo "Added $apps/$(launcher_id).desktop"
        exit 0
        ;;
    --remove-launcher)
        rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/applications/$(launcher_id).desktop"
        echo "Removed the launcher"
        exit 0
        ;;
    -h|--help)
        sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    -*) die "unknown option $1 (see --help)" ;;
esac

# The Windows user is WINE_USER on every computer, whoever runs it: Wine names it after $USER. After WINE_USER is changed
# in game.conf, the user folder and the registry's paths to it are renamed once.
USERS="$PREFIX/drive_c/users"
if [ ! -d "$USERS/$WINE_USER" ]; then
    mapfile -t found < <(find "$USERS" -mindepth 1 -maxdepth 1 -type d ! -name Public ! -name Default -printf '%f\n')
    [ ${#found[@]} -eq 1 ] || die "can't tell which folder in $USERS is the player's: rename it to $WINE_USER"
    old="${found[0]}"
    echo "Renaming the Windows user $old to $WINE_USER"
    mv "$USERS/$old" "$USERS/$WINE_USER" || die "couldn't rename $USERS/$old"
    old_re="$(printf '%s' "$old" | sed 's/[.[\*^$/]/\\&/g')"
    for reg in "$PREFIX"/*.reg; do
        sed -i -e "s/\\\\\\\\users\\\\\\\\$old_re\\\\\\\\/\\\\\\\\users\\\\\\\\$WINE_USER\\\\\\\\/g" \
               -e "s/\\\\\\\\users\\\\\\\\$old_re\"/\\\\\\\\users\\\\\\\\$WINE_USER\"/g" "$reg"
    done
fi
export USER="$WINE_USER" LOGNAME="$WINE_USER"

# What Wine writes about the computer it runs on is taken out of the registry before and after each run, so the folder
# never carries it to the next one: its font list (with paths into the home folder; rebuilt at every start), values
# naming files in the home folder or this folder, the [Volatile Environment] (user and host name) and the host name.
scrub_registry() {
    local f
    for f in "$PREFIX"/*.reg; do
        [ -f "$f" ] || continue
        Z_HOME="Z:${HOME//\//\\\\}" Z_HERE="Z:${HERE//\//\\\\}" Z_DATA="Z:${DATA//\//\\\\}" awk '
            function names(p) { return p != "Z:" && (index($0, p "\\\\") || index($0, p "\"")) }
            /^\[/ { k = $0; sub(/\][^\]]*$/, "", k); skip = (k == "[Volatile Environment")
                    font = (k ~ /\\\\Fonts$/ || k ~ /\\\\External Fonts$/) }
            skip { next }
            /^"/ {
                if (font && index($0, "Z:\\\\")) next
                if (names(ENVIRON["Z_HOME"]) || names(ENVIRON["Z_HERE"]) || names(ENVIRON["Z_DATA"])) next
                if ($0 ~ /^"ComputerName"="/) { print "\"ComputerName\"=\"UWP-GAME\""; next }
                if ($0 ~ /^"Hostname"="/) { print "\"Hostname\"=\"uwp-game\""; next }
            }
            { print }' "$f" > "$f.scrub" && mv "$f.scrub" "$f"
    done
}
scrub_registry

# the game's name and picture in the in-game menu
[ -n "${WINE_OVERLAY_TITLE:-}" ] || [ -z "$TITLE" ] || export WINE_OVERLAY_TITLE="$TITLE"
[ -n "${WINE_OVERLAY_LOGO:-}" ] || [ ! -f "$DATA/icon.png" ] || export WINE_OVERLAY_LOGO="$DATA/icon.png"

if [ -z "$KIND" ]; then
# a Store app's options from game.conf
# full screen even when the game last asked to launch windowed (wine-pogue 12.0-rc2-pogue16 and newer)
if [ "$WINDOWED" = 1 ]; then export WINE_CORE_WINDOWED=1; else export WINE_CORE_FULLSCREEN=1; fi
[ "$FPS_HUD" = 1 ] && export DXVK_HUD=fps
export WINE_UWP_CONF_DONE=1   # game.conf has the app's conf in it: Wine doesn't run its own copy again
export WINE_UWP_OFFLINE="$OFFLINE"
export WINE_UWP_BLOCK_NET="$BLOCK_NET"
[ "$BLOCK_ADS" = 1 ] && export WINE_UWP_BLOCK_ADS=1
# the mouse pointer over the game: idle hides it until the mouse moves (wine-pogue 12.0-rc2-pogue16 and newer)
[ -n "$POINTER" ] && export WINE_POINTER="$POINTER"
[ -n "$PHONE" ] && export WINE_UWP_PHONE="$PHONE"
[ -n "$GAMERTAG" ] && export WINE_UWP_GAMERTAG="$GAMERTAG"
if [ -n "$GAMERPIC" ]; then
    case "$GAMERPIC" in /*) pic="$GAMERPIC" ;; *) pic="$DATA/$GAMERPIC"; [ -f "$pic" ] || pic="$HERE/$GAMERPIC" ;; esac
    if [ -f "$pic" ]; then export WINE_UWP_GAMERPIC="$pic"; else echo "warning: GAMERPIC $pic isn't there" >&2; fi
fi
if [ -n "$MC_SKIN" ]; then
    case "$MC_SKIN" in /*) skin="$MC_SKIN" ;; *) skin="$DATA/$MC_SKIN"; [ -f "$skin" ] || skin="$HERE/$MC_SKIN" ;; esac
    if [ -f "$skin" ]; then
        export WINE_UWP_MC_SKIN="$skin" WINE_UWP_MC_SKIN_MODEL="${MC_SKIN_MODEL:-classic}"
    else
        echo "warning: MC_SKIN $skin isn't there" >&2
    fi
fi
[ -n "$XBL_DENY" ] && export WINE_UWP_XBL_DENY="$XBL_DENY"
if [ ${#DLC[@]} -gt 0 ]; then
    WINE_APP_STORE_PACKAGES="$(IFS=';'; echo "${DLC[*]}")"
    export WINE_APP_STORE_PACKAGES
fi
else
    # a game installed from a disc finds it in its CD drive, D:
    if [ -n "$DISC" ]; then
        mkdir -p "$PREFIX/dosdevices"
        [ -e "$PREFIX/dosdevices/c:" ] || ln -s ../drive_c "$PREFIX/dosdevices/c:"
        [ -e "$PREFIX/dosdevices/z:" ] || ln -s / "$PREFIX/dosdevices/z:"
        ln -sfn "$HERE/$DISC" "$PREFIX/dosdevices/d:"
    fi
    # a whole Windows is asked to shut down, not stopped under it
    if [ "$SHUTDOWN_FILE" = 1 ]; then export WINEDOSBOX_STOP_FILE="$DATA/logs/shut-down"; rm -f "$WINEDOSBOX_STOP_FILE"; fi
fi
# What the game may reach. It isn't started when it can't be kept to that here.
WRAPPER=()
NET=""
[ "$INTERNET_ONLY" = 1 ] && NET=remote
[ "$LOCAL_NET" = 1 ] && NET=lan
[ "$BLOCK_NET" = 1 ] && NET=none
case "$NET" in
    remote|lan)
        # its Wine does it, where it is one that can; DOSBox isn't one of Wine's programs
        if [ "$NATIVE" = 1 ] || ! grep -qx "net $NET" "$HERE/wine-pogue/share/wine/uwp/runner" 2>/dev/null; then
            die "this copy can't keep the game to a part of the network, so it isn't started: set LOCAL_NET and INTERNET_ONLY to 0 in $DATA/game.conf, and BLOCK_NET to 1 for no network at all"
        fi
        export WINE_UWP_BLOCK_NET=0 WINE_UWP_NET="$NET"
        ;;
    none)
        export WINE_UWP_BLOCK_NET=1
        if [ "$NATIVE" = 1 ]; then
            WRAPPER=(unshare --map-current-user --net --)
            "${WRAPPER[@]}" true 2>/dev/null ||
                die "this computer can't cut the game off from the network (unshare doesn't work here), so it isn't started: set BLOCK_NET to 0 in $DATA/game.conf to play it with the network"
        fi
        ;;
esac
if [ "$MANGOHUD" = 1 ]; then
    if command -v mangohud >/dev/null; then WRAPPER+=(mangohud); else echo "warning: MANGOHUD=1 but MangoHud isn't installed" >&2; fi
fi
if [ "$GAMEMODE" = 1 ]; then
    if command -v gamemoderun >/dev/null; then WRAPPER+=(gamemoderun); else echo "warning: GAMEMODE=1 but GameMode isn't installed" >&2; fi
fi
if [ -n "${1:-}" ]; then
    # every file named (several open together, one per line: Media Player plays them as a queue), or a link
    UWP_OPEN_FILE=
    for f in "$@"; do
        if [ -e "$f" ]; then f="$(readlink -f "$f")"; fi
        UWP_OPEN_FILE="${UWP_OPEN_FILE:+$UWP_OPEN_FILE$'\n'}$f"
    done
    export UWP_OPEN_FILE
fi
declare -F game_fixes >/dev/null && game_fixes

LOGS="$DATA/logs"
mkdir -p "$LOGS"
cd "$APP" || exit 1
rm -f "$PREFIX/drive_c/crash.txt"
LOG="$LOGS/run-$(date +%Y%m%d-%H%M%S).log"
echo "Logging to $LOG"
: > "$LOG"
# Stopped (Ctrl+C, the terminal closed, a kill): end the game too, and still take this computer out of the registry.
# Wine runs in the background so the signal is handled at once rather than when the game exits.
stopped() {
    trap - INT TERM HUP
    echo "Stopping the game"
    if [ "$SHUTDOWN_FILE" = 1 ]; then
        echo "Asking Windows to shut down (stop again to force it)"
        echo shutdown > "$WINEDOSBOX_STOP_FILE"
        trap 'wineserver -k' INT TERM HUP
    else
        wineserver -k
    fi
    wineserver -w
    scrub_registry
    echo "=== stopped at $(date +%T) ===" >> "$LOG"
    exit 130
}
trap stopped INT TERM HUP
if [ "$KIND" = game ]; then
    program=("$HERE/$EXE" "${ARGS[@]}")
    case "${EXE,,}" in *.bat) program=(cmd /c "${program[@]}") ;; esac
else
    program=("$EXE")
fi
"${WRAPPER[@]}" wine "${program[@]}" >> "$LOG" 2>&1 &
wait $!
RC=$?
trap - INT TERM HUP
wineserver -w   # let the prefix shut down first, so the exit line is the log's last
scrub_registry
echo "=== process exited with status $RC at $(date +%T) ===" >> "$LOG"
if [ -f "$PREFIX/drive_c/crash.txt" ]; then
    cp "$PREFIX/drive_c/crash.txt" "${LOG%.log}.crash.txt"
    echo "Crash backtrace saved to ${LOG%.log}.crash.txt"
fi
echo "Exited with status $RC"
prune() { find "$LOGS" -maxdepth 1 -type f -name "$1" -printf '%T@ %p\n' | sort -rn | tail -n +9 | cut -d' ' -f2- | xargs -r -d '\n' rm -f --; }
prune "run-[0-9]*.log"
prune "run-[0-9]*.crash.txt"
exit $RC
