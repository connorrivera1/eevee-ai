#!/usr/bin/env python3
"""Generate Eevee's reel-dark map style (owner reel frames 4-6).

Reads the committed Apple-dark fork (appleDark.style.json — itself a regrade
of CARTO dark-matter, so widths/ramps/filters are CARTO's) and regrades it to
the owner-supplied reel frames: a near-black navy canvas where the road
network is the picture — a glowing violet web, brightest on motorways — with
green route/park accents and dim grey labels. Two structural additions the
reel shows that the Apple grade lacked:

  * glow underlays — a wide, blurred copy of each sec/pri/trunk/mot stroke,
    inserted beneath the road strokes, which is what makes the web glow;
  * road refs — the reel's small green/blue route markers along the roads
    (M-refs blue, everything else green, matching the frames).

Run on the Mac:  python3 scripts/makeReelDarkStyle.py   (from apps/desktop/ui)
Writes:          src/assets/reelDark.style.json

The output is committed, not generated at build time, so the style is
reviewable and the build has no network step.
"""

import json
import re
import sys

SRC = "src/assets/appleDark.style.json"
OUT = "src/assets/reelDark.style.json"

# ---------------------------------------------------------------- palette
# Sampled against the reel frames: land barely lighter than the void, water
# darkest of all, every road violet, motorways toward bright periwinkle.

GROUND = "#0e1119"
LANDCOVER = "#0f1320"
RESIDENTIAL = "#111524"
PARK = "#142419"
WATER = "#05070d"
WATER_SHADOW = "#04060b"
WATERWAY = "#16283c"

# Cases join the violet family (the reel web has no dark outlines): they act
# as the thin base stroke at low zoom and a slightly deeper edge at street
# level.
ROAD_CASE = "#2c2c55"
ROAD_MOT_CASE = "#4b4890"
ROAD_TRUNK_CASE = "#443f85"
ROAD_SERVICE = "#3d3e6b"
ROAD_MINOR = "#47487e"
ROAD_SEC = "#5b5cae"
ROAD_PRI = "#6f6fd2"
ROAD_TRUNK = "#7f7ce8"
ROAD_MOT = "#928cf2"
ROAD_PATH = "#3a3b66"
RAIL = "#333657"
AEROWAY = "#232741"

BOUNDARY = "#2e3346"
BOUNDARY_FAINT = "#262b3c"

LABEL_PLACE = "#d6dbe6"
LABEL_SUBURB = "#9aa2b5"
LABEL_ROAD = "#aab1c2"
LABEL_ROAD_MAJOR = "#c0c6d4"
LABEL_WATER = "#3f5a78"
GREEN = "#43cf7f"
SHIELD_BLUE = "#6f9df2"
HALO = "#060810"

def hexok(c):
    return re.fullmatch(r"#[0-9a-fA-F]{6}", c) is not None

for name, val in list(globals().items()):
    if name.isupper() and isinstance(val, str) and val.startswith("#"):
        assert hexok(val), f"bad hex {name}"

# --------------------------------------------------- per-layer paint rules
# Matched top-down by regex on layer id; first hit wins. Only the listed
# paint keys are overridden — widths, ramps and filters stay CARTO's, which
# keeps the hierarchy sane while the ink turns reel-violet.

RULES = [
    (r"^background$",            {"background-color": GROUND}),
    (r"^landcover$",             {"fill-color": LANDCOVER}),
    (r"^park_",                  {"fill-color": PARK, "fill-opacity": 0.85}),
    (r"^landuse_residential$",   {"fill-color": RESIDENTIAL}),
    (r"^landuse$",               {"fill-color": LANDCOVER}),
    (r"^waterway$",              {"line-color": WATERWAY}),
    (r"^water$",                 {"fill-color": WATER}),
    (r"^water_shadow$",          {"fill-color": WATER_SHADOW}),
    (r"^aeroway",                {"line-color": AEROWAY}),
    (r"^boundary_county$",       {"line-color": BOUNDARY_FAINT}),
    (r"^boundary_state$",        {"line-color": BOUNDARY}),
    (r"^boundary_country",       {"line-color": BOUNDARY}),

    (r"^(tunnel|road|bridge)_mot_case",      {"line-color": ROAD_MOT_CASE}),
    (r"^(tunnel|road|bridge)_trunk_case",    {"line-color": ROAD_TRUNK_CASE}),
    (r"^(tunnel|road|bridge)_\w+_case",      {"line-color": ROAD_CASE}),
    (r"^(tunnel|road|bridge)_path$",         {"line-color": ROAD_PATH}),
    (r"^(tunnel|road|bridge)_service_fill$", {"line-color": ROAD_SERVICE}),
    (r"^(tunnel|road|bridge)_minor_fill$",   {"line-color": ROAD_MINOR}),
    (r"^(tunnel|road|bridge)_sec_fill",      {"line-color": ROAD_SEC}),
    (r"^(tunnel|road|bridge)_pri_fill",      {"line-color": ROAD_PRI}),
    (r"^(tunnel|road|bridge)_trunk_fill",    {"line-color": ROAD_TRUNK}),
    (r"^(tunnel|road|bridge)_mot_fill",      {"line-color": ROAD_MOT}),
    (r"^(tunnel_)?rail$",                    {"line-color": RAIL}),
    (r"^(tunnel_)?rail_dash$",               {"line-color": RAIL}),

    (r"^waterway_label$|^watername_", {"text-color": LABEL_WATER, "text-halo-color": HALO}),
    (r"^place_(hamlet|suburbs|villages)$", {"text-color": LABEL_SUBURB, "text-halo-color": HALO}),
    (r"^place_",                 {"text-color": LABEL_PLACE, "text-halo-color": HALO}),
    (r"^roadname_(major|pri)$",  {"text-color": LABEL_ROAD_MAJOR, "text-halo-color": HALO}),
    (r"^roadname_",              {"text-color": LABEL_ROAD, "text-halo-color": HALO}),
    (r"^housenumber$",           {"text-color": "#3e4356", "text-halo-color": HALO}),
]

# ------------------------------------------------------------ glow underlays
# The reel's web glows: each glowing class gets a wide, blurred copy of its
# stroke beneath every road layer. Widths are independent zoom ramps (the
# base widths are CARTO stop-functions, unpleasant to scale in place).

GLOW_CLASSES = {
    "sec":   (0.30, [5, 1.5, 10, 3.5, 14, 9, 18, 22]),
    "pri":   (0.34, [5, 2.0, 10, 5.0, 14, 12, 18, 28]),
    "trunk": (0.38, [5, 2.5, 10, 6.0, 14, 14, 18, 32]),
    "mot":   (0.42, [5, 3.0, 10, 7.0, 14, 16, 18, 36]),
}

GLOW_COLOR = {
    "sec": ROAD_SEC,
    "pri": ROAD_PRI,
    "trunk": ROAD_TRUNK,
    "mot": ROAD_MOT,
}

def glow_for(layer, cls):
    opacity, stops = GLOW_CLASSES[cls]
    width = ["interpolate", ["exponential", 1.3], ["zoom"]]
    for z, w in zip(stops[0::2], stops[1::2]):
        width += [z, w]
    glow = {
        "id": layer["id"] + "_glow",
        "type": "line",
        "source": layer["source"],
        "source-layer": layer["source-layer"],
        "layout": {"line-cap": "round", "line-join": "round"},
        "paint": {
            "line-color": GLOW_COLOR[cls],
            "line-width": width,
            "line-blur": width,
            # Mirrors the primary style: the glow belongs to the regional
            # altitudes; left on at street zoom it doubles every stroke's
            # apparent width and the web reads as fuzzy spaghetti.
            "line-opacity": [
                "interpolate", ["linear"], ["zoom"],
                9, opacity, 11.5, 0,
            ],
        },
    }
    for key in ("filter", "minzoom", "maxzoom"):
        if key in layer:
            glow[key] = layer[key]
    return glow

# ------------------------------------------------------------ layers dropped
# Mirrors the primary style (makeReelMapStyle.py): building geometry and the
# amenity POI ladder belong to the street-navigation style this was forked
# from and appear in none of the owner's reference frames. Dropped here too so
# the fallback rung cannot reintroduce the look the primary style removed —
# a fallback that renders a different map is a bug that only shows up when the
# network is already having a bad day.
DROP_LAYERS = {
    "building",
    "building-top",
    "building-extrude",
    "poi_stadium",
    "poi_park",
}

def main():
    style = json.load(open(SRC))
    assert style.get("version") == 8, "unexpected style version"

    before = len(style["layers"])
    style["layers"] = [l for l in style["layers"] if l["id"] not in DROP_LAYERS]
    dropped = before - len(style["layers"])
    assert dropped == len(DROP_LAYERS), (
        f"expected to drop {len(DROP_LAYERS)} layers, dropped {dropped} — "
        "the base style's layer ids have moved"
    )

    touched = 0
    for layer in style["layers"]:
        for pattern, paint in RULES:
            if re.search(pattern, layer["id"]):
                layer.setdefault("paint", {}).update(paint)
                touched += 1
                break

    # The reel shows the whole web at regional zoom (frames 4 and 6): CARTO
    # keeps road fills for street level only, so the major fills — and their
    # glows below — surface much earlier. Widths clamp to their lowest stop
    # there, which is exactly the reel's thin glowing filaments.
    EARLY = {"mot": 5, "trunk": 5, "pri": 7, "sec": 9}
    for layer in style["layers"]:
        m = re.fullmatch(r"(road|bridge)_(mot|trunk|pri|sec)_fill(_noramp)?", layer["id"])
        if m and "minzoom" in layer:
            layer["minzoom"] = min(layer["minzoom"], EARLY[m.group(2)])

    # Surface (road_/bridge_) strokes glow; tunnels stay flat.
    glow_layers = [
        glow_for(layer, cls)
        for layer in style["layers"]
        for cls in GLOW_CLASSES
        if re.fullmatch(rf"(road|bridge)_{cls}_fill(_ramp|_noramp)?", layer["id"])
    ]
    first_road = next(
        i for i, l in enumerate(style["layers"]) if l["id"].startswith("road_")
    )
    style["layers"][first_road:first_road] = glow_layers

    # The reel's route markers: refs along the roads, M-refs blue, the rest
    # green. Fonts and source mirror the existing roadname layers.
    roadname = next(l for l in style["layers"] if l["id"] == "roadname_pri")
    style["layers"].append({
        "id": "roadref",
        "type": "symbol",
        "source": roadname["source"],
        "source-layer": roadname["source-layer"],
        "minzoom": 7,
        "filter": ["all", ["has", "ref"], ["!=", ["get", "ref"], ""]],
        "layout": {
            "symbol-placement": "line-center",
            "symbol-spacing": 400,
            "text-field": ["get", "ref"],
            "text-font": roadname["layout"]["text-font"],
            "text-size": 9,
            "text-letter-spacing": 0.05,
        },
        "paint": {
            "text-color": [
                "match", ["get", "class"],
                "motorway", SHIELD_BLUE,
                GREEN,
            ],
            "text-halo-color": HALO,
            "text-halo-width": 1.6,
        },
    })

    # The globe skin and atmosphere, mirrored from makeReelMapStyle.py so the
    # fallback rung shows the same planet: NASA Blue Marble (keyless GIBS
    # WMTS, untrusted-external, display only) full-ink at globe altitude and
    # fading out beneath the violet web by z9.5; transparent space so the
    # scene's starfield shows through; blue atmosphere hugging the limb.
    style["sky"] = {
        "sky-color": "rgba(4, 8, 18, 0)",
        "horizon-color": "rgba(110, 175, 255, 0.75)",
        "fog-color": "rgba(24, 60, 120, 0.7)",
        "sky-horizon-blend": 0.6,
        "horizon-fog-blend": 0.55,
        "fog-ground-blend": 0.62,
        "atmosphere-blend": [
            "interpolate", ["linear"], ["zoom"], 4.5, 1, 6.5, 0,
        ],
    }
    style["sources"]["blue_marble"] = {
        "type": "raster",
        "tiles": [
            "https://gibs.earthdata.nasa.gov/wmts/epsg3857/best/"
            "BlueMarble_ShadedRelief_Bathymetry/default/"
            "GoogleMapsCompatible_Level8/{z}/{y}/{x}.jpeg"
        ],
        "tileSize": 256,
        "maxzoom": 8,
        "attribution": "NASA GIBS Blue Marble",
    }
    first_road = next(
        i for i, l in enumerate(style["layers"])
        if l["id"].startswith("road_") or l["id"].startswith("tunnel_")
    )
    style["layers"][first_road:first_road] = [{
        "id": "blue_marble",
        "type": "raster",
        "source": "blue_marble",
        "paint": {
            "raster-opacity": [
                "interpolate", ["linear"], ["zoom"],
                5.0, 1, 6.5, 0.4, 8.0, 0.18, 9.5, 0,
            ],
            "raster-saturation": 0.18,
            "raster-contrast": 0.16,
            "raster-brightness-max": 0.95,
        },
    }]

    style["name"] = "Eevee Reel Dark"
    json.dump(style, open(OUT, "w"), separators=(",", ":"))
    print(
        f"wrote {OUT}: {len(style['layers'])} layers, "
        f"{touched} regraded, {len(glow_layers)} glow underlays"
    )

if __name__ == "__main__":
    sys.exit(main())
