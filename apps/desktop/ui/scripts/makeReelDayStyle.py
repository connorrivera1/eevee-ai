#!/usr/bin/env python3
"""Regrade the reel map into its DAY face — cream, Apple-Maps-adjacent.

Owner, 2026-08-07 (with an Apple Maps frame attached): "when viewing the
locations though, the color scheme should look nice, something like this,
only day-time and like a cream color instead of dark blue." So: the same
cartography the reel style draws — same layers, same label ladder, same
Blue Marble globe, same flat-vector rule — with every colour of the night
palette mapped onto a warm daylight one. Cream ground, white road web with
amber motorways, sage parks, daylight water, warm ink labels with cream
halos.

Space is NOT day: the sky/atmosphere entries are left exactly as the night
style has them, because the globe still hangs in black space with stars
(same owner message) — day begins where the descent lands.

Derives from the committed `src/assets/reelMap.style.json` rather than the
Liberty base, so the two styles cannot drift structurally: this script only
knows colours. Every source colour must be consumed and every layer walked;
an unmapped colour is a hard error, not a pass-through, so a regenerated
night style with a new ink fails loudly here instead of shipping half-dark.

Run on the Mac:  python3 scripts/makeReelDayStyle.py   (from apps/desktop/ui)
Writes:          src/assets/reelDay.style.json

The output is committed, not generated at build time, so the style is
reviewable and the build has no network step.
"""

import json
import sys

SRC = "src/assets/reelMap.style.json"
OUT = "src/assets/reelDay.style.json"

# Night hex -> day hex. Keys are every colour the night style contains
# (checked below); values are the daylight grade.
REMAP = {
    # grounds
    "#0d101a": "#f6f0e1",  # ground -> cream
    "#181c30": "#efe8d5",  # residential haze -> deeper cream
    "#12241a": "#c8dcae",  # wood
    "#101f15": "#d5e5bd",  # grass
    "#12141f": "#f0e5c3",  # sand
    "#101722": "#e9f1f3",  # ice
    "#132318": "#cde2b1",  # park
    "#1d3a28": "#b4cf96",  # park outline
    "#11201a": "#c3dcb0",  # pitch
    "#101c15": "#d0dfc1",  # cemetery
    "#151726": "#f4e4dd",  # hospital -> soft rose
    "#131628": "#f0e8cf",  # school -> beige
    # water
    "#04060c": "#a8c9e6",  # water -> daylight blue
    "#0a1424": "#9cc0e0",  # water, deep stop
    "#14263a": "#9cc0e0",  # waterway
    "#33506e": "#4e7ba6",  # water labels
    # the road web: white ladder on cream, amber motorways (the Apple read)
    "#4f5288": "#f3ecd9",  # service
    "#6265a8": "#f9f4e4",  # minor
    "#7679c2": "#fdf9ec",  # secondary + links
    "#9a9de2": "#fffef7",  # primary
    "#b9bcf5": "#f7d385",  # motorway
    "#43466e": "#e3d9c0",  # path
    "#1e1f3d": "#d8ccae",  # casing
    "#35395e": "#c4b99f",  # rail
    "#20233f": "#e5ddc7",  # aeroway
    "#3a4055": "#b1a78f",  # boundary
    # labels: warm ink, cream halo
    "#dfe3ee": "#3d3626",  # city
    "#b9bfd2": "#4f473a",  # town
    "#8d94ab": "#6b6252",  # village
    "#7e879e": "#8a8069",  # state (letterspaced, stays subtle)
    "#9aa2b8": "#5a5240",  # country
    "#a9b2d8": "#6e6450",  # road
    "#6f7690": "#7d7360",  # poi
    "#05070d": "#f6f0e1",  # halo -> cream
    "#3fbf78": "#3e7d4a",  # park label green, darkened for cream
    "#2f9e63": "#3e8e5a",  # pill green
    # masses
    "#141830": "#eadfc8",  # building
    "#1c2140": "#dacdb2",  # building line
    # transit
    "#4da3ff": "#3d84d6",
    "#a9cdfa": "#33659c",
}

# Colours that pass through untouched, each for a stated reason.
KEEP = {
    "#ffffff",                    # shield text on sprite/pill fills
    "#3f6fd8",                    # route pill blue: already a day colour
    "rgba(4, 8, 18, 0)",          # sky: space stays black behind the stars
    "rgba(24, 60, 120, 0.7)",     # atmosphere fog at the limb
    "rgba(110, 175, 255, 0.75)",  # atmosphere horizon at the limb
}


def walk(node, seen):
    if isinstance(node, dict):
        return {k: walk(v, seen) for k, v in node.items()}
    if isinstance(node, list):
        return [walk(v, seen) for v in node]
    if isinstance(node, str):
        if node in REMAP:
            seen.add(node)
            return REMAP[node]
        if node in KEEP:
            seen.add(node)
            return node
        lowered = node.lower()
        if lowered.startswith("#") or lowered.startswith(("rgb(", "rgba(", "hsl(")):
            raise SystemExit(f"unmapped colour in night style: {node!r}")
    return node


def daybreak(day):
    """Hold the ground and the sea dark while the surface is a sphere.

    The planet hangs in black space (Blue Marble fades out from zoom 5 to
    9.5); a flat-cream ground under it pokes past the raster at the limb as
    bright wedges — caught on the first capture of this style. So the two
    base colours ride the same descent the marble rides: night until the
    sphere beat is over, day by the time the marble has mostly gone. The
    result reads as dawn breaking on the way down, which is the transition
    the owner's two references (dark space, day-time streets) imply.
    """
    for layer in day["layers"]:
        if layer["id"] == "background":
            layer["paint"]["background-color"] = [
                "interpolate", ["linear"], ["zoom"],
                5, "#0d101a",
                7, "#f6f0e1",
            ]
        if layer["id"] == "water":
            layer["paint"]["fill-color"] = [
                "interpolate", ["linear"], ["zoom"],
                5, "#04060c",
                7, "#a8c9e6",
                12, "#9cc0e0",
            ]


def main():
    with open(SRC) as fh:
        style = json.load(fh)
    seen = set()
    day = walk(style, seen)
    unused = (set(REMAP) | KEEP) - seen
    if unused:
        raise SystemExit(f"mapped colours the night style no longer has: {sorted(unused)}")
    daybreak(day)
    day["name"] = "eevee-reel-day"
    with open(OUT, "w") as fh:
        json.dump(day, fh, indent=2)
        fh.write("\n")
    print(f"wrote {OUT}: {len(day['layers'])} layers, {len(seen)} colours regraded")


if __name__ == "__main__":
    sys.exit(main())
