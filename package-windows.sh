#!/usr/bin/env bash
# Build RustSuite for 64-bit Windows: dist/rustsuite-windows-x64.zip.
#
# With WINDOWS_SIGN_PFX (a code-signing certificate as a .pfx file) and
# WINDOWS_SIGN_PASSWORD, RustSuite.exe is Authenticode-signed. Until a program
# has a reputation, Windows SmartScreen asks once before the first start: More
# info > Run anyway.
#
# Run it in Git Bash on 64-bit Windows, with the Rust toolchain.
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"

case "$(uname -s)-$(uname -m)" in
    MINGW*-x86_64|MSYS*-x86_64) ;;
    *) echo "Build this in Git Bash on 64-bit Windows." >&2; exit 1 ;;
esac

echo ">> building the release"
./release.sh
REL="$(ls -dt dist/rustsuite_*/ | head -1)"
REL="${REL%/}"
TS="${REL#dist/rustsuite_}"

OUT="$DIR/build/windows"
APP="$OUT/RustSuite"
rm -rf "$OUT"
mkdir -p "$APP"

echo ">> the program"
# The icon is built into the program (crates/rustsuite/build.rs).
cp "$REL/rustsuite.exe" "$APP/RustSuite.exe"
if [ -n "${WINDOWS_SIGN_PFX:-}" ]; then
    echo ">> signing"
    SIGNTOOL="$(ls -d "/c/Program Files (x86)/Windows Kits/10/bin/"10.*/x64/signtool.exe | sort -V | tail -1)"
    # Git Bash would turn the /options into paths.
    MSYS2_ARG_CONV_EXCL='*' "$SIGNTOOL" sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 \
        /f "$(cygpath -w "$WINDOWS_SIGN_PFX")" /p "${WINDOWS_SIGN_PASSWORD:-}" "$(cygpath -w "$APP/RustSuite.exe")"
fi

echo ">> zip"
mkdir -p dist
rm -f dist/.rustsuite-windows-x64.new.zip
# zip when it is installed; otherwise Windows' own tar, which writes zips too.
if command -v zip >/dev/null 2>&1; then
    ( cd "$OUT" && zip -qr "$DIR/dist/.rustsuite-windows-x64.new.zip" RustSuite )
else
    ( cd "$OUT" && "$(cygpath -S)/tar.exe" -a -cf "$(cygpath -w "$DIR/dist/.rustsuite-windows-x64.new.zip")" RustSuite )
fi
mv -f dist/.rustsuite-windows-x64.new.zip dist/rustsuite-windows-x64.zip

echo
echo "Built dist/rustsuite-windows-x64.zip ($(du -h dist/rustsuite-windows-x64.zip | cut -f1)), version $TS"
echo "Unpack it anywhere and run RustSuite\\RustSuite.exe. Windows asks once before"
echo "the first start: More info > Run anyway."
