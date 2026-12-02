#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Render every logo asset from docs/images/logo.svg (the source of truth).
# Needs rsvg-convert (librsvg) and Python with Pillow.
set -eu
cd "$(dirname "$0")/.."
rsvg-convert -w 512 -h 512 docs/images/logo.svg -o docs/images/logo-512.png
rsvg-convert -w 128 -h 128 docs/images/logo.svg -o docs/images/logo-128.png
rsvg-convert -w 256 -h 256 docs/images/logo.svg -o crates/hematite-gui/assets/logo-icon.png
# The in-app logo is a grayscale shading mask the GUI tints with the accent color.
python3 -I - crates/hematite-gui/assets/logo-icon.png crates/hematite-gui/assets/logo-mask.png <<'PY'
import sys
from PIL import Image
src = Image.open(sys.argv[1]).convert("RGBA")
mask = Image.new("RGBA", src.size)
sp, mp = src.load(), mask.load()
for y in range(src.size[1]):
    for x in range(src.size[0]):
        r, g, b, a = sp[x, y]
        lum = max(0, min(255, int(r / 235 * 255)))
        mp[x, y] = (lum, lum, lum, a)
mask.save(sys.argv[2])
PY
echo "logo assets rendered"
