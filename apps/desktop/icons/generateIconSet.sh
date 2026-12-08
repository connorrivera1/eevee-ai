#!/bin/bash
# Regenerates every bundled icon size from icon.png (1024×1024 master,
# produced by `swift renderIcon.swift` from icon.source.html).
set -euo pipefail
cd "$(dirname "$0")"

png() { sips -z "$1" "$1" icon.png --out "$2" >/dev/null; }
# 16–32px renditions use the simplified master (wordmark dropped, heavier
# stroke) so the mark never renders as a smudge.
pngsmall() { sips -z "$1" "$1" icon.small.png --out "$2" >/dev/null; }

pngsmall 32 32x32.png
png 64   64x64.png
png 128  128x128.png
png 256  128x128@2x.png

# Windows / store tiles.
for pair in "30 Square30x30Logo" "44 Square44x44Logo" "71 Square71x71Logo" \
            "89 Square89x89Logo" "107 Square107x107Logo" "142 Square142x142Logo" \
            "150 Square150x150Logo" "284 Square284x284Logo" "310 Square310x310Logo" \
            "50 StoreLogo"; do
  set -- $pair
  if [ "$1" -le 44 ]; then pngsmall "$1" "$2.png"; else png "$1" "$2.png"; fi
done

# macOS .icns via iconutil.
rm -rf icon.iconset && mkdir icon.iconset
for s in 16 32 128 256 512; do
  if [ "$s" -le 32 ]; then
    pngsmall "$s" "icon.iconset/icon_${s}x${s}.png"
    pngsmall $((s*2)) "icon.iconset/icon_${s}x${s}@2x.png"
  else
    png "$s" "icon.iconset/icon_${s}x${s}.png"
    png $((s*2)) "icon.iconset/icon_${s}x${s}@2x.png"
  fi
done
iconutil -c icns icon.iconset -o icon.icns
rm -rf icon.iconset

# Windows .ico (multi-size) via sips + a tiny Python packer.
python3 - <<'PY'
import struct, subprocess, os
sizes = [16, 32, 48, 64, 128, 256]
def src(s): return "icon.small.png" if s <= 32 else "icon.png"
entries, blobs = [], []
for s in sizes:
    tmp = f"/tmp/eevee_ico_{s}.png"
    subprocess.run(["sips", "-z", str(s), str(s), src(s), "--out", tmp],
                   capture_output=True, check=True)
    blobs.append(open(tmp, "rb").read())
    os.remove(tmp)
offset = 6 + 16 * len(sizes)
out = struct.pack("<HHH", 0, 1, len(sizes))
for s, blob in zip(sizes, blobs):
    d = 0 if s >= 256 else s
    out += struct.pack("<BBBBHHII", d, d, 0, 0, 1, 32, len(blob), offset)
    offset += len(blob)
open("icon.ico", "wb").write(out + b"".join(blobs))
print("icon.ico:", len(sizes), "sizes")
PY

echo "icon set regenerated from icon.png"
