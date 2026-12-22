#!/usr/bin/env bash
# Build RustSuite for Apple Silicon Macs: dist/rustsuite-macos-arm64.dmg.
#
# With MACOS_SIGN_IDENTITY (a "Developer ID Application" certificate in the
# keychain) and MACOS_NOTARY_PROFILE (a profile saved by
# `xcrun notarytool store-credentials`), the app is signed with the hardened
# runtime and the disk image is notarized. Without them the app is signed ad hoc
# and not notarised: the first start is allowed once under System Settings >
# Privacy & Security > Open Anyway.
#
# Needs: an Apple Silicon Mac with the Rust toolchain.
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$DIR"

[ "$(uname -s)-$(uname -m)" = "Darwin-arm64" ] || { echo "Build this on an Apple Silicon Mac." >&2; exit 1; }
ID="${MACOS_SIGN_IDENTITY:-}"
[ -z "$ID" ] || [ -n "${MACOS_NOTARY_PROFILE:-}" ] || { echo "MACOS_SIGN_IDENTITY needs MACOS_NOTARY_PROFILE: a Developer ID build is notarized." >&2; exit 1; }

echo ">> building the release"
./release.sh
REL="$(ls -dt dist/rustsuite_*/ | head -1)"
REL="${REL%/}"
TS="${REL#dist/rustsuite_}"
# A bundle version is up to three numbers: 20261203-190612 -> 2026.1203.190612.
VERSION="${TS:0:4}.$((10#${TS:4:4})).$((10#${TS:9:6}))"

# Signed in a fresh folder: macOS refuses changes to an app bundle at a path it has
# launched from, so signing in place fails once a previous build has been run.
OUT="$(mktemp -d)/mac"
trap 'rm -rf "$(dirname "$OUT")"' EXIT
APP="$OUT/RustSuite.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo ">> the program"
cp "$REL/rustsuite" "$APP/Contents/MacOS/RustSuite"

echo ">> app icon"
ICONSET="$OUT/RustSuite.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -s format png -z $s $s icon/rustsuite.svg --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    sips -s format png -z $((s * 2)) $((s * 2)) icon/rustsuite.svg --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/RustSuite.icns"

echo ">> Info.plist"
# The browser needs macOS 12 or later.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleExecutable</key>
    <string>RustSuite</string>
    <key>CFBundleIconFile</key>
    <string>RustSuite.icns</string>
    <key>CFBundleIdentifier</key>
    <string>dev.rustsuite.RustSuite</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>RustSuite</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$VERSION</string>
    <key>CFBundleVersion</key>
    <string>$VERSION</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST
plutil -lint -s "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# Apple Silicon runs only signed code.
if [ -n "$ID" ]; then
    echo ">> signing with $ID"
    codesign --force --options runtime --timestamp --sign "$ID" "$APP"
else
    echo ">> signing ad hoc"
    codesign --force --sign - "$APP"
fi
codesign --verify --deep --strict "$APP"

rm -rf build/mac
mkdir -p build/mac
ditto "$APP" build/mac/RustSuite.app
codesign --verify --deep --strict build/mac/RustSuite.app

echo ">> disk image"
STAGE="$OUT/dmg"
mkdir -p "$STAGE"
cp -a "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f dist/.rustsuite-macos-arm64.dmg.new.dmg
hdiutil create -quiet -volname "RustSuite" -srcfolder "$STAGE" -fs HFS+ -format ULFO \
    -ov dist/.rustsuite-macos-arm64.dmg.new.dmg
if [ -n "$ID" ]; then
    echo ">> notarizing"
    codesign --timestamp --sign "$ID" dist/.rustsuite-macos-arm64.dmg.new.dmg
    xcrun notarytool submit dist/.rustsuite-macos-arm64.dmg.new.dmg --keychain-profile "$MACOS_NOTARY_PROFILE" --wait
    xcrun stapler staple dist/.rustsuite-macos-arm64.dmg.new.dmg
fi
mv -f dist/.rustsuite-macos-arm64.dmg.new.dmg dist/rustsuite-macos-arm64.dmg

echo
echo "Built dist/rustsuite-macos-arm64.dmg ($(du -h dist/rustsuite-macos-arm64.dmg | cut -f1)), version $TS"
echo "Open it, drag RustSuite to Applications, and start it."
[ -n "$ID" ] || echo "The first start is refused once: allow it under System Settings > Privacy & Security > Open Anyway."
