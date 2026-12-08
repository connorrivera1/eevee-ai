#!/usr/bin/env python3
"""Generate Eevee's Apple-dark map style.

Forks CARTO's dark-matter GL style (fetched to /tmp/dm.json) and regrades
every layer to Apple Maps dark-mode's palette and hierarchy, then adds the
2.5D building extrusions Apple shows at street level.

Run on the Mac:  python3 makeAppleDarkStyle.py
Writes:          apps/desktop/ui/src/assets/appleDark.style.json

The output is committed, not generated at build time, so the style is
reviewable and the build has no network step.
"""

import json
import re
import sys

SRC = "/tmp/dm.json"
OUT = "src/assets/appleDark.style.json"

# ---------------------------------------------------------------- palette
# Sampled against Apple Maps dark mode (macOS 15/16): warm-grey ground,
# steel-blue water, sage parks, light road ink with amber motorways.

GROUND = "#212530"
LANDCOVER = "#232833"
RESIDENTIAL = "#252a35"
PARK = "#243b31"
WATER = "#1e3c58"
WATER_SHADOW = "#1a3650"
WATERWAY = "#274663"

BUILDING = "#2a2f3b"
BUILDING_TOP = "#303645"
BUILDING_EXTRUDE = "#323848"

ROAD_MINOR_CASE = "#181c24"
ROAD_MINOR = "#3d434f"
ROAD_SERVICE = "#343a46"
ROAD_SEC = "#4a515f"
ROAD_PRI = "#5b6373"
ROAD_TRUNK = "#6e7686"
ROAD_MOT_CASE = "#4a4433"
ROAD_MOT = "#9f9268"
ROAD_PATH = "#3a3f4a"
RAIL = "#3c4250"
AEROWAY = "#2c313c"

BOUNDARY = "#4a5162"
BOUNDARY_FAINT = "#3a4050"

LABEL_PLACE = "#e9ecf2"
LABEL_SUBURB = "#aeb6c4"
LABEL_ROAD = "#a0a8b6"
LABEL_ROAD_MAJOR = "#b6bdca"
LABEL_WATER = "#7d9ab8"
LABEL_PARK = "#83ac93"
HALO = "#14171e"

def hexok(c):
    return re.fullmatch(r"#[0-9a-fA-F]{6}", c) is not None

for name, val in list(globals().items()):
    if name.isupper() and isinstance(val, str) and val.startswith("#"):
        assert hexok(val), f"bad hex {name}"

# --------------------------------------------------- per-layer paint rules
# Matched top-down by regex on layer id; first hit wins. Only the listed
# paint keys are overridden — widths, ramps and filters stay CARTO's, which
# keeps the hierarchy sane while the ink turns Apple.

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

    (r"^(tunnel|road|bridge)_service_case$", {"line-color": ROAD_MINOR_CASE}),
    (r"^(tunnel|road|bridge)_minor_case$",   {"line-color": ROAD_MINOR_CASE}),
    (r"^(tunnel|road|bridge)_sec_case",      {"line-color": ROAD_MINOR_CASE}),
    (r"^(tunnel|road|bridge)_pri_case",      {"line-color": ROAD_MINOR_CASE}),
    (r"^(tunnel|road|bridge)_trunk_case",    {"line-color": ROAD_MINOR_CASE}),
    (r"^(tunnel|road|bridge)_mot_case",      {"line-color": ROAD_MOT_CASE}),
    (r"^(tunnel|road|bridge)_path$",         {"line-color": ROAD_PATH}),
    (r"^(tunnel|road|bridge)_service_fill$", {"line-color": ROAD_SERVICE}),
    (r"^(tunnel|road|bridge)_minor_fill$",   {"line-color": ROAD_MINOR}),
    (r"^(tunnel|road|bridge)_sec_fill",      {"line-color": ROAD_SEC}),
    (r"^(tunnel|road|bridge)_pri_fill",      {"line-color": ROAD_PRI}),
    (r"^(tunnel|road|bridge)_trunk_fill",    {"line-color": ROAD_TRUNK}),
    (r"^(tunnel|road|bridge)_mot_fill",      {"line-color": ROAD_MOT}),
    (r"^(tunnel_)?rail$",                    {"line-color": RAIL}),
    (r"^(tunnel_)?rail_dash$",               {"line-color": RAIL}),

    (r"^building$",              {"fill-color": BUILDING}),
    (r"^building-top$",          {"fill-color": BUILDING_TOP}),

    (r"^waterway_label$|^watername_", {"text-color": LABEL_WATER, "text-halo-color": HALO}),
    (r"^place_(hamlet|suburbs|villages)$", {"text-color": LABEL_SUBURB, "text-halo-color": HALO}),
    (r"^place_",                 {"text-color": LABEL_PLACE, "text-halo-color": HALO}),
    (r"^poi_park$",              {"text-color": LABEL_PARK, "text-halo-color": HALO}),
    (r"^poi_",                   {"text-color": LABEL_SUBURB, "text-halo-color": HALO}),
    (r"^roadname_(major|pri)$",  {"text-color": LABEL_ROAD_MAJOR, "text-halo-color": HALO}),
    (r"^roadname_",              {"text-color": LABEL_ROAD, "text-halo-color": HALO}),
    (r"^housenumber$",           {"text-color": "#5a6170", "text-halo-color": HALO}),
]

def main():
    style = json.load(open(SRC))
    assert style.get("version") == 8, "unexpected style version"

    touched = 0
    for layer in style["layers"]:
        for pattern, paint in RULES:
            if re.search(pattern, layer["id"]):
                layer.setdefault("paint", {}).update(paint)
                touched += 1
                break

    # Apple's 2.5D blocks: extrude buildings from z15 with real heights when
    # the tiles carry them, a plausible uniform height when they don't.
    building_src = next(l for l in style["layers"] if l["id"] == "building")
    style["layers"].insert(
        style["layers"].index(next(l for l in style["layers"] if l["id"] == "building-top")) + 1,
        {
            "id": "building-extrude",
            "type": "fill-extrusion",
            "source": building_src["source"],
            "source-layer": building_src.get("source-layer", "building"),
            "minzoom": 14.5,
            "paint": {
                "fill-extrusion-color": BUILDING_EXTRUDE,
                "fill-extrusion-height": [
                    "coalesce", ["get", "render_height"], 12,
                ],
                "fill-extrusion-base": [
                    "coalesce", ["get", "render_min_height"], 0,
                ],
                "fill-extrusion-opacity": 0.72,
            },
        },
    )

    style["name"] = "Eevee Apple Dark"
    json.dump(style, open(OUT, "w"), separators=(",", ":"))
    print(f"wrote {OUT}: {len(style['layers'])} layers, {touched} regraded")

if __name__ == "__main__":
    sys.exit(main())
