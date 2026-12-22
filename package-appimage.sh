#!/usr/bin/env bash
# Build a single-file, self-contained RustSuite AppImage for Linux, for this
# machine's architecture: dist/rustsuite-<arch>.appimage.
#
# It runs where the C library is as new as the build machine's or newer, so release
# builds run on the oldest supported Ubuntu (see linux-app.yml).
#
# Needs: the Rust toolchain with the interface's build libraries, and internet
# the first time (to fetch appimagetool).
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"
source "$DIR/tools/versions"
ARCH="$(uname -m)"
TOOL_SHA="APPIMAGETOOL_SHA256_$ARCH" RUNTIME_SHA="APPIMAGE_RUNTIME_SHA256_$ARCH"
TOOL_SHA="${!TOOL_SHA:-}" RUNTIME_SHA="${!RUNTIME_SHA:-}"
[ -n "$TOOL_SHA" ] && [ -n "$RUNTIME_SHA" ] || { echo "tools/versions pins no appimagetool or AppImage runtime for $ARCH" >&2; exit 1; }

echo ">> building the release"
./release.sh
REL="$(ls -dt dist/rustsuite_*/ | head -1)"
REL="${REL%/}"

# appimagetool is executed here, so an unverified download is never run.
AIT="$HOME/.cache/rustsuite/appimagetool-$ARCH-${APPIMAGETOOL_VERSION}.AppImage"
if [ ! -x "$AIT" ]; then
    echo ">> fetching appimagetool ${APPIMAGETOOL_VERSION}"
    mkdir -p "$(dirname "$AIT")"
    curl -fsSL -o "$AIT" "https://github.com/AppImage/appimagetool/releases/download/${APPIMAGETOOL_VERSION}/appimagetool-$ARCH.AppImage"
    got="$(sha256sum "$AIT" | cut -d' ' -f1)"
    if [ "$got" != "$TOOL_SHA" ]; then
        echo "appimagetool sha256 mismatch:" >&2
        echo "  expected $TOOL_SHA (update the pin in tools/versions?)" >&2
        echo "  got      $got" >&2
        rm -f "$AIT"
        exit 1
    fi
    chmod +x "$AIT"
fi

echo ">> assembling AppDir"
rm -rf AppDir
mkdir -p AppDir/usr/bin
cp "$REL/rustsuite" AppDir/usr/bin/RustSuite
cp crates/rustsuite-ui/assets/icons/rustsuite_256.png AppDir/rustsuite.png
cat > AppDir/AppRun <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
# The system allocator otherwise keeps a pool of memory per thread, hundreds of megabytes never given back.
export MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX:-2}"
exec "$HERE/usr/bin/RustSuite" "$@"
RUN
chmod +x AppDir/AppRun
{ cat icon/rustsuite.desktop; echo "Exec=RustSuite %f"; } > AppDir/rustsuite.desktop

# The program at the head of every AppImage. appimagetool would fetch it unpinned
# on each run; this one is checked, so a release always carries the same known bytes.
AIR="$HOME/.cache/rustsuite/appimage-runtime-$ARCH-${RUNTIME_SHA:0:16}"
if [ ! -s "$AIR" ]; then
    echo ">> fetching the AppImage runtime"
    mkdir -p "$(dirname "$AIR")"
    curl -fsSL -o "$AIR" "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-$ARCH"
fi
got="$(sha256sum "$AIR" | cut -d' ' -f1)"
if [ "$got" != "$RUNTIME_SHA" ]; then
    echo "AppImage runtime sha256 mismatch:" >&2
    echo "  expected $RUNTIME_SHA (update the pin in tools/versions?)" >&2
    echo "  got      $got" >&2
    rm -f "$AIR"
    exit 1
fi

echo ">> packing the AppImage"
# Moved into place in one step, so a running copy of the old one keeps its file.
OUT="dist/rustsuite-$ARCH.appimage"
rm -f "dist/.rustsuite-$ARCH.appimage.new"
ARCH="$ARCH" "$AIT" --appimage-extract-and-run --runtime-file "$AIR" AppDir "dist/.rustsuite-$ARCH.appimage.new"
mv -f "dist/.rustsuite-$ARCH.appimage.new" "$OUT"

echo
echo "Built $OUT"
echo "Run it with:  chmod +x $OUT && ./$OUT"
