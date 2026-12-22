#!/usr/bin/env bash
# Build a self-contained, timestamped release of RustSuite for this machine.
#
# The UTC timestamp names the folder, dist/rustsuite_<timestamp>/, and is the
# version the app shows in its title.
set -e
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"

# RUSTSUITE_BUILD names the build instead, so a package made later for a
# published release (the macOS app) carries that release's own identifier.
TS="${RUSTSUITE_BUILD:-$(date -u +%Y%m%d-%H%M%S)}"
[[ "$TS" =~ ^[0-9]{8}-[0-9]{6}$ ]] || { echo "RUSTSUITE_BUILD must look like 20261019-085441, not $TS" >&2; exit 1; }
echo "Release build $TS (UTC)"

case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) EXE=rustsuite.exe ;;
    *) EXE=rustsuite ;;
esac
echo "Compiling..."
RUSTSUITE_VERSION="$TS" cargo build --release --locked -p rustsuite
BIN="${CARGO_TARGET_DIR:-target}/release"

mkdir -p dist
OUT="dist/rustsuite_${TS}"
# Keep the three newest releases and drop the rest.
ls -dt dist/rustsuite_*/ 2>/dev/null | tail -n +3 | while read -r old; do rm -rf "$old"; done
rm -rf "$OUT"
mkdir -p "$OUT"
cp "$BIN/$EXE" "$OUT/"

echo
echo "Built $OUT ($(du -sh "$OUT" | cut -f1))"
echo "Run it with:  $OUT/$EXE"
