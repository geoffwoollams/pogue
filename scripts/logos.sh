#!/bin/sh
# Makes assets/logos/*.png, what runs each kind of game, from the logos of the runners' repositories. Run it after one of
# them has changed, on a desktop that isn't in use, and look at every picture.
#
# usage: scripts/logos.sh <folder with the runners' repositories> <Electron program>
set -eu
[ $# = 2 ] || { echo "usage: $0 RUNNERS_FOLDER ELECTRON" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
runners=$(cd "$1" && pwd)
data=$(mktemp -d)
trap 'rm -rf "$data"' EXIT
"$2" --no-sandbox --ozone-platform=x11 --user-data-dir="$data" "$here/logos.js" "$runners" "$here/../assets/logos"
