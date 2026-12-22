#!/usr/bin/env bash
# Install the RustSuite launcher icon and menu entry for the current user.
#
# The icon goes into the hicolor theme, which every desktop falls back to.
#
# No root needed: everything goes under ~/.local/share. Pass --system to install
# for all users instead (needs sudo).
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
[ "$(uname -s)" = Linux ] || { echo "install-desktop.sh is for Linux desktops only." >&2; exit 1; }

SCOPE="user"
[ "${1:-}" = "--system" ] && SCOPE="system"

if [ "$SCOPE" = "system" ]; then
    ICONROOT="/usr/share/icons/hicolor"
    APPDIR="/usr/share/applications"
else
    ICONROOT="$HOME/.local/share/icons/hicolor"
    APPDIR="$HOME/.local/share/applications"
fi

echo "Installing RustSuite desktop entry ($SCOPE scope)..."

mkdir -p "$ICONROOT/scalable/apps"
cp "$DIR/icon/rustsuite.svg" "$ICONROOT/scalable/apps/rustsuite.svg"

for size in 16 24 32 48 64 128 256; do
    mkdir -p "$ICONROOT/${size}x${size}/apps"
    cp "$DIR/crates/rustsuite-ui/assets/icons/rustsuite_${size}.png" "$ICONROOT/${size}x${size}/apps/rustsuite.png"
done

# The menu entry starts this checkout's release build.
BIN="$DIR/target/release/rustsuite"
[ -x "$BIN" ] || echo "  note: $BIN is not built yet (cargo build --release); the entry starts it once it is"
mkdir -p "$APPDIR"
# Quoted as the desktop entry spec asks: \ " ` $ take a backslash, then every backslash is doubled, and % is doubled.
EXEC="$(printf '%s' "$BIN" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')"
{ cat "$DIR/icon/rustsuite.desktop"; echo "Exec=\"$EXEC\" %f"; } > "$APPDIR/rustsuite.desktop"
chmod +x "$APPDIR/rustsuite.desktop" 2>/dev/null || true

# Refresh the caches so the entry appears without a logout.
command -v gtk-update-icon-cache >/dev/null 2>&1 && \
    gtk-update-icon-cache -f -t "$ICONROOT" >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && \
    update-desktop-database "$APPDIR" >/dev/null 2>&1 || true

echo "Installed:"
echo "  icon  -> $ICONROOT/{scalable,*x*}/apps/rustsuite.*"
echo "  entry -> $APPDIR/rustsuite.desktop"
echo "RustSuite should now appear in your application menu with its own icon."
