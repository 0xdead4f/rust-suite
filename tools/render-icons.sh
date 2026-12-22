#!/usr/bin/env bash
# Redraw every raster of icon/rustsuite.svg: the PNGs compiled into the app (and installed by
# install-desktop.sh and the AppImage) and the Windows icon. Run it after changing the SVG, on a
# Mac: sips draws the SVG. Each size is drawn from the SVG itself, whose 25-unit grid lands on
# whole pixels at 16, 32, 48 and 64; scaling one big PNG down would blur those edges.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=crates/rustsuite-ui/assets/icons
for s in 16 24 32 48 64 128 256; do
    sips -s format png -z $s $s icon/rustsuite.svg --out "$OUT/rustsuite_$s.png" >/dev/null
done
# An .ico is a small directory in front of the PNGs.
python3 - "$OUT" icon/rustsuite.ico <<'PY'
import struct, sys
folder, ico = sys.argv[1:]
sizes = [16, 24, 32, 48, 64, 128, 256]
pngs = [open(f"{folder}/rustsuite_{s}.png", "rb").read() for s in sizes]
at, head = 6 + 16 * len(sizes), struct.pack("<HHH", 0, 1, len(sizes))
for s, png in zip(sizes, pngs):
    head += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(png), at)
    at += len(png)
open(ico, "wb").write(head + b"".join(pngs))
PY
file "$OUT"/*.png icon/rustsuite.ico
