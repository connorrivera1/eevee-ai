#!/usr/bin/env python3
"""Generate Eevee's reel map style — the owner reel frames, identical.

Forks OSM Liberty as served by OpenFreeMap (vendored: liberty.base.json;
keyless OpenMapTiles vector tiles, shield sprites, Noto glyphs, NE2 shaded
relief for the low-zoom globe beat) and regrades every layer to the owner's
reel frames 4–6: a near-black navy canvas, water as a void, the road web in
thin pale violet with subtle glow on the majors, urban masses as a faint
violet haze, dense grey place labels, letterspaced state names, green park
labels, and route markers — real sprite shields for US interstates/routes,
green/blue text-pills elsewhere (GB A-roads green, M-roads blue, exactly as
the frames read).

Run on the Mac:  python3 scripts/makeReelMapStyle.py   (from apps/desktop/ui)
Writes:          src/assets/reelMap.style.json

The output is committed, not generated at build time, so the style is
reviewable and the build has no network step.
"""

import json
import re
import sys

SRC = "scripts/liberty.base.json"
OUT = "src/assets/reelMap.style.json"

# ---------------------------------------------------------------- palette

GROUND = "#0d101a"
RESIDENTIAL = "#181c30"          # the reel's violet urban haze
WOOD = "#12241a"
GRASS = "#101f15"
SAND = "#12141f"
ICE = "#101722"
PARK = "#132318"
PARK_OUTLINE = "#1d3a28"
PITCH = "#11201a"
CEMETERY = "#101c15"
HOSPITAL = "#151726"
SCHOOL = "#131628"
WATER = "#04060c"
WATERWAY = "#14263a"

ROAD_SERVICE = "#4f5288"
ROAD_MINOR = "#6265a8"
ROAD_SECONDARY = "#7679c2"
ROAD_PRIMARY = "#9a9de2"
ROAD_MOTORWAY = "#b9bcf5"
ROAD_LINK = "#7679c2"
ROAD_PATH = "#43466e"
CASING = "#1e1f3d"
RAIL = "#35395e"
AEROWAY = "#20233f"

BOUNDARY = "#3a4055"

LABEL_CITY = "#dfe3ee"
LABEL_TOWN = "#b9bfd2"
LABEL_VILLAGE = "#8d94ab"
LABEL_STATE = "#7e879e"
LABEL_COUNTRY = "#9aa2b8"
LABEL_WATER = "#33506e"
LABEL_ROAD = "#a9b2d8"
LABEL_POI = "#6f7690"
GREEN = "#3fbf78"
PILL_GREEN = "#2f9e63"
PILL_BLUE = "#3f6fd8"
HALO = "#05070d"
BUILDING = "#141830"
BUILDING_LINE = "#1c2140"
TRANSIT = "#4da3ff"
TRANSIT_LABEL = "#a9cdfa"

def hexok(c):
    return re.fullmatch(r"#[0-9a-fA-F]{6}", c) is not None

for name, val in list(globals().items()):
    if name.isupper() and isinstance(val, str) and val.startswith("#"):
        assert hexok(val), f"bad hex {name}"

# --------------------------------------------------- per-layer paint rules
# Matched top-down by regex on layer id; first hit wins. Only the listed
# keys are overridden — widths, ramps and filters stay Liberty's, which
# keeps the cartography intact while the ink turns reel-dark.

RULES = [
    (r"^background$",         {"background-color": GROUND}),
    # The shaded relief carries the reel's low-zoom globe texture, dimmed
    # to a whisper so it reads as terrain in the dark, not daylight.
    (r"^natural_earth$",      {"raster-opacity": 0.08}),
    (r"^park$",               {"fill-color": PARK, "fill-outline-color": PARK_OUTLINE}),
    (r"^park_outline$",       {"line-color": PARK_OUTLINE}),
    (r"^landuse_residential$", {"fill-color": RESIDENTIAL, "fill-opacity": 0.5}),
    (r"^landcover_wood$",     {"fill-color": WOOD}),
    (r"^landcover_grass$",    {"fill-color": GRASS}),
    (r"^landcover_ice$",      {"fill-color": ICE}),
    (r"^landcover_sand$",     {"fill-color": SAND}),
    (r"^landcover_wetland$",  {"fill-color": WATERWAY, "fill-opacity": 0.15}),
    (r"^landuse_(pitch|track)$", {"fill-color": PITCH}),
    (r"^landuse_cemetery$",   {"fill-color": CEMETERY}),
    (r"^landuse_hospital$",   {"fill-color": HOSPITAL}),
    (r"^landuse_school$",     {"fill-color": SCHOOL}),
    (r"^waterway_(tunnel|river|other)$", {"line-color": WATERWAY}),
    (r"^water$",              {"fill-color": WATER}),
    (r"^aeroway_fill$",       {"fill-color": AEROWAY}),
    (r"^aeroway_(runway|taxiway)$", {"line-color": AEROWAY}),

    # Roads: every casing joins the dark violet; fills go pale up the
    # hierarchy. Tunnels ride the same ink slightly dimmed by their dashes.
    (r"casing$",              {"line-color": CASING}),
    (r"^(tunnel|road|bridge)_motorway_link$", {"line-color": ROAD_LINK}),
    (r"^(tunnel|road|bridge)_link$",          {"line-color": ROAD_LINK}),
    (r"^(tunnel|road|bridge)_motorway$",      {"line-color": ROAD_MOTORWAY}),
    (r"^(tunnel|road|bridge)_trunk_primary$", {"line-color": ROAD_PRIMARY}),
    (r"^(tunnel|road|bridge)_secondary_tertiary$", {"line-color": ROAD_SECONDARY}),
    (r"^(tunnel|road|bridge)_(minor|street)$", {"line-color": ROAD_MINOR}),
    (r"^(tunnel|road|bridge)_service_track$", {"line-color": ROAD_SERVICE}),
    (r"path_pedestrian",      {"line-color": ROAD_PATH}),
    (r"rail",                 {"line-color": RAIL}),

    (r"^boundary_",           {"line-color": BOUNDARY}),

    (r"^waterway_line_label$", {"text-color": LABEL_WATER, "text-halo-color": HALO}),
    (r"^water_name_",         {"text-color": LABEL_WATER, "text-halo-color": HALO}),
    (r"^highway-name-",       {"text-color": LABEL_ROAD, "text-halo-color": HALO}),
    (r"^airport$",            {"text-color": LABEL_POI, "text-halo-color": HALO}),
    (r"^label_other$",        {"text-color": LABEL_VILLAGE, "text-halo-color": HALO}),
    (r"^label_village$",      {"text-color": LABEL_VILLAGE, "text-halo-color": HALO}),
    (r"^label_town$",         {"text-color": LABEL_TOWN, "text-halo-color": HALO}),
    (r"^label_state$",        {"text-color": LABEL_STATE, "text-halo-color": HALO}),
    (r"^label_city",          {"text-color": LABEL_CITY, "text-halo-color": HALO}),
    (r"^label_country_",      {"text-color": LABEL_COUNTRY, "text-halo-color": HALO}),
]

# ------------------------------------------------------------ layers dropped
# Liberty is a general-purpose street style; the frames are not. Two families
# of layer belong to the map-as-navigation-app it was forked from and to
# nothing in the owner's reference frames, so they are deleted rather than
# pushed past a minzoom — a minzoom is a promise about the camera, and the
# camera is not the only thing that can move.
#
#   * building / building-3d — extruded and flat building geometry. No frame
#     shows building footprints at any altitude; the aesthetic is deliberately
#     non-photoreal, and the extrusion layer is what made the live map read as
#     a street-level 3D navigation view.
#   * poi_r1 / poi_r7 / poi_r20 / poi_transit — the dense amenity icon ladder
#     (shops, clinics, bus stops, individual venues). This is the icon clutter
#     the frames conspicuously lack. Park names and airports survive, because
#     the frames do show those, sparsely.
#   * road_one_way_arrow / _opposite — Liberty draws these from the sprite's
#     `arrow` icon, which is near-black because Liberty's ground is white. On
#     this ground they are invisible, and there were 138 of them in a single
#     Manhattan frame: pure symbol-placement cost for marks nobody can see.
DROP_LAYERS = {
    "building",
    "building-3d",
    "poi_r1",
    "poi_r7",
    "poi_r20",
    "poi_transit",
    "road_one_way_arrow",
    "road_one_way_arrow_opposite",
}

# ------------------------------------------------------------ glow underlays
# The reel's majors glow softly at the REGIONAL altitudes — that is what the
# frames show, and it is also where the glow must stay. Left on at street
# zoom the blurred underlay doubles every stroke's apparent width and the
# web reads as fuzzy spaghetti (owner, 2026-07-28: "the more I zoom in, the
# uglier it gets and the older the UI seems"). Opacity therefore tapers to
# nothing by z11.5; past that the strokes are crisp.

GLOW = {
    "road_motorway":       (ROAD_MOTORWAY, 0.26, [5, 2.5, 8, 5, 12, 10, 16, 22]),
    "road_trunk_primary":  (ROAD_PRIMARY, 0.22, [5, 2, 8, 4, 12, 8, 16, 18]),
    "bridge_motorway":     (ROAD_MOTORWAY, 0.26, [5, 2.5, 8, 5, 12, 10, 16, 22]),
    "bridge_trunk_primary": (ROAD_PRIMARY, 0.22, [5, 2, 8, 4, 12, 8, 16, 18]),
}

def glow_for(layer, color, opacity, stops):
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
            "line-color": color,
            "line-width": width,
            "line-blur": width,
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


# ------------------------------------------------------------ road hierarchy
# Liberty's width ramps were drawn for a daylight navigation map, and on this
# ground they render every class as a fat pale worm from z10 up. These ramps
# are graded against Apple's dark mode instead: minors are hairlines that
# only grow substance at true street zoom, and the hierarchy stays legible
# because width and brightness move together, not because everything is wide.
# Casings track their fill plus a sliver so the edge never outgrows the road.

def width_ramp(stops):
    ramp = ["interpolate", ["exponential", 1.3], ["zoom"]]
    for z, w in zip(stops[0::2], stops[1::2]):
        ramp += [z, w]
    return ramp

ROAD_WIDTHS = {
    # class pattern → (fill stops, casing delta)
    r"^(tunnel|road|bridge)_motorway$":
        ([5, 0.8, 8, 1.6, 10, 2.4, 13, 4.0, 16, 8.0, 18, 16.0], 1.6),
    r"^(tunnel|road|bridge)_trunk_primary$":
        ([5, 0.5, 8, 1.1, 10, 1.7, 13, 3.0, 16, 7.0, 18, 14.0], 1.4),
    r"^(tunnel|road|bridge)_secondary_tertiary$":
        ([7, 0.4, 10, 1.1, 13, 2.2, 16, 5.5, 18, 11.0], 1.2),
    r"^(tunnel|road|bridge)_(minor|street)$":
        ([10, 0.5, 13, 1.4, 16, 4.0, 18, 9.0], 1.0),
    r"^(tunnel|road|bridge)_(motorway_link|link)$":
        ([10, 0.8, 13, 1.6, 16, 3.6, 18, 7.0], 1.2),
    r"^(tunnel|road|bridge)_service_track$":
        ([13, 0.5, 16, 2.0, 18, 5.0], 0.8),
}

def retune_road_widths(style):
    for layer in style["layers"]:
        lid = layer["id"]
        is_casing = lid.endswith("_casing")
        base = lid[: -len("_casing")] if is_casing else lid
        for pattern, (stops, delta) in ROAD_WIDTHS.items():
            if re.fullmatch(pattern, base):
                if is_casing:
                    widened = list(stops)
                    widened[1::2] = [w + delta for w in stops[1::2]]
                    layer.setdefault("paint", {})["line-width"] = (
                        width_ramp(widened)
                    )
                else:
                    layer.setdefault("paint", {})["line-width"] = (
                        width_ramp(stops)
                    )
                break

# ------------------------------------------------------ deep-zoom cartography
# Every reference frame is regional, so nothing above roughly z10 was ever
# looked at — and nothing could be, because the scene booted MapLibre with
# `interactive: false` and the owner physically could not zoom in. Now that he
# can ("I should see street names if I zoom in enough"), the inner zooms have
# to hold up on their own. Measured against a z16 Manhattan frame, four things
# did not. None of this touches the regional framing the frames were matched
# against.

def tune_for_deep_zoom(style):
    by_id = {l["id"]: l for l in style["layers"]}

    # 1. Sidewalks. OpenMapTiles files the whole kerbside network under class
    #    `path`, so Liberty drew a fat dashed band down both sides of every
    #    street: at z16 the dashes, not the streets, were the dominant mark in
    #    the frame, and Apple draws none of them. The distinguishing tag is
    #    `subclass`, and the value is `footway` — NOT `sidewalk`, which is an
    #    OSM tag OpenMapTiles does not carry through. Measured over Lower
    #    Manhattan the rendered mix was footway 10, steps 8, pedestrian 5,
    #    path 1, so dropping `footway` removes the kerbs and leaves the park
    #    paths, stairs and pedestrian streets this aesthetic does want.
    for lid in (
        "road_path_pedestrian",
        "bridge_path_pedestrian",
        "bridge_path_pedestrian_casing",
        "tunnel_path_pedestrian",
    ):
        layer = by_id[lid]
        layer["filter"] = [
            "all",
            layer["filter"],
            ["!=", ["coalesce", ["get", "subclass"], ""], "footway"],
        ]

    # 2. Pedestrian areas. `road_area_pattern` fills plazas and station
    #    forecourts from the sprite's `pedestrian_polygon` hatch, which is
    #    drawn for Liberty's white ground — on this one it came out as the
    #    brightest thing in the frame. A flat fill in the urban haze puts it
    #    back where it belongs. The pattern has to be removed rather than
    #    recoloured: `fill-pattern` wins over `fill-color`.
    area = by_id["road_area_pattern"]
    area["paint"].pop("fill-pattern", None)
    area["paint"].update({"fill-color": RESIDENTIAL, "fill-opacity": 0.55})

    # 3. The place-label ladder handed over badly at exactly the altitude the
    #    camera rests at. ARRIVE_ZOOM is 8.8; `label_state` stopped at 8 and
    #    `label_country_*` ran to 9, so at rest the country name was still
    #    stamped across the frame while the state name had already gone, and
    #    an arriving traverse dropped the state names in its last moment.
    #    Country now hands off to state and state to city/town, with neither
    #    boundary sitting on top of where the camera lands.
    state = by_id["label_state"]
    state["maxzoom"] = 11
    state["layout"]["text-size"] = [
        "interpolate", ["linear"], ["zoom"], 5, 10, 8, 14, 11, 17,
    ]
    for lid in ("label_country_1", "label_country_2", "label_country_3"):
        by_id[lid]["maxzoom"] = 7

    # 4. Neighbourhood names (SoHo, Little Italy) come through `label_other`,
    #    whose size ramp stopped at z12 — so at street zoom a district was set
    #    smaller than the streets inside it, which is the hierarchy upside
    #    down. It grows past the street labels now, as Apple's does.
    by_id["label_other"]["layout"]["text-size"] = [
        "interpolate", ["linear"], ["zoom"], 8, 9, 12, 10, 15, 12.5, 17, 14.5,
    ]

    # Street names sat directly on the road they name, in a colour a shade off
    # it, behind a hairline halo. LABEL_ROAD carries the brighter ink; a real
    # halo is the rest of the difference between "there are labels" and being
    # able to read them.
    for layer in style["layers"]:
        if layer["id"].startswith("highway-name-"):
            layer["paint"]["text-halo-width"] = 1.4
            layer["paint"]["text-halo-blur"] = 0.4


# --------------------------------------------------------------- the globe
# Owner direction (2026-07-28, live review): "it should literally look like
# Earth" — and the descent must stay one coherent world rather than popping
# from a photograph to a diagram. Three pieces, tuned live in mapdev.html:
#
#   * A NASA Blue Marble raster (GIBS, keyless WMTS, same untrusted-external
#     display-only class as OpenFreeMap/CARTO) skins the planet at globe
#     altitude, then *persists as a fading under-layer* beneath the violet
#     road web through the regional zooms — full ink at z5, a whisper of
#     terrain at z8, gone by z9.5. That overlap with the projection blend
#     (sphere below z5, flat above 6.5) is what makes the descent seamless.
#   * A style-level sky: transparent space (the scene's starfield shows
#     through), with a blue atmosphere hugging the limb that fades out as
#     the sphere gives way to the flat sheet.
#   * The globe is CLEAN — the reference frame is Earth from space, not a
#     labelled atlas. Place/country/ocean labels and boundary ink hold back
#     until the descent is underway.

BLUE_MARBLE_TILES = (
    "https://gibs.earthdata.nasa.gov/wmts/epsg3857/best/"
    "BlueMarble_ShadedRelief_Bathymetry/default/GoogleMapsCompatible_Level8/"
    "{z}/{y}/{x}.jpeg"
)

def add_earth_globe(style):
    # The atmosphere is a SOFT limb, not a drawn ring.
    #
    # `horizon-color` at 0.75 with tight blends rendered a crisp bright circle
    # whose radius is set by the camera, not by the sphere — so at some window
    # aspects it sat visibly INSIDE the globe's silhouette and cut across it.
    # Owner report: "Globe looks weird with this on it. I wouldn't mind it if
    # it actually fit around the globe, but it doesn't." It cannot be made to
    # fit by moving it, because nothing here positions it; the fix is to stop
    # it being an edge at all. Alpha down and every blend widened, which
    # leaves the diffuse blue limb the reference frames actually show.
    #
    # ONLY the horizon alpha moves. The three blend factors were widened here
    # once as well and that erased the planet outright — `fog-ground-blend`
    # near 1 pulls fog all the way over the ground, so the sphere rendered as
    # empty space. They stay at their proven values; the band alone is dimmed.
    # Left exactly as committed. Every value here was tuned before this
    # session and every attempt to "improve" it on 2026-08-05 made things
    # worse: dimming `horizon-color` did nothing visible, widening the blends
    # erased the planet, and `fog-ground-blend: 0` put a hard bright ring back
    # on it. The ring the owner reported was never this block at all — it was
    # `.map-atmosphere`, a CSS circle, and deleting that was the whole fix.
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
        "tiles": [BLUE_MARBLE_TILES],
        "tileSize": 256,
        "maxzoom": 8,
        "attribution": "NASA GIBS Blue Marble",
    }
    marble = {
        "id": "blue_marble",
        "type": "raster",
        "source": "blue_marble",
        "paint": {
            # Graded to the reference frames, which are the authority here.
            # The planet in them is a DARK BLUE ball: the oceans read as deep
            # blue, the continents sit a shade above black, and the only
            # bright thing is the atmospheric limb the sky layer draws. A
            # full-brightness Blue Marble is a different picture entirely —
            # vivid ocean, tan Sahara, green forest — so brightness is capped
            # well down and saturation pulled back just far enough that the
            # desert stops blazing while the water stays blue.
            "raster-opacity": [
                "interpolate", ["linear"], ["zoom"],
                5.0, 1, 6.5, 0.4, 8.0, 0.18, 9.5, 0,
            ],
            "raster-saturation": -0.28,
            "raster-contrast": 0.06,
            "raster-brightness-max": 0.3,
        },
    }
    # Above every ground fill (it replaces them wholesale at globe altitude)
    # and below the aeroway/road/label stack that has to read over it.
    idx = next(
        i for i, l in enumerate(style["layers"]) if l["id"] == "aeroway_fill"
    )
    style["layers"][idx:idx] = [marble]

    by_id = {l["id"]: l for l in style["layers"]}
    # Clean sphere: nothing textual before the descent is underway. The
    # resting globe and the traverse apex sit at z3; the first label tier
    # arrives with the country names once the camera is genuinely falling.
    for lid, floor in (
        ("label_country_1", 4.0),
        ("label_country_2", 4.0),
        ("label_country_3", 4.0),
        ("label_city", 5.0),
        ("label_city_capital", 5.0),
        ("water_name_point_label", 4.0),
        ("water_name_line_label", 4.0),
    ):
        layer = by_id[lid]
        layer["minzoom"] = max(layer.get("minzoom", 0), floor)
    # Boundary ink fades up as the photograph fades out, so the sphere is a
    # planet rather than a political atlas.
    for layer in style["layers"]:
        if layer["id"].startswith("boundary_"):
            layer.setdefault("paint", {})["line-opacity"] = [
                "interpolate", ["linear"], ["zoom"], 3, 0.25, 5.5, 1,
            ]


# ------------------------------------------------------- street-level detail
# Owner direction (2026-07-28): Apple-Maps-grade detail when zoomed in —
# stations, streets, buildings — in the same violet/blue family as the rest
# of the surface. Flat fills only: H-D25's ban on fill-extrusion stands.

def add_buildings(style):
    building = {
        "id": "building_flat",
        "type": "fill",
        "source": "openmaptiles",
        "source-layer": "building",
        "minzoom": 14,
        "paint": {
            "fill-color": BUILDING,
            "fill-outline-color": BUILDING_LINE,
            "fill-opacity": [
                "interpolate", ["linear"], ["zoom"], 14.5, 0, 15.5, 0.85,
            ],
        },
    }
    # Under the road stack, like Apple: streets carve through the mass.
    idx = next(
        i for i, l in enumerate(style["layers"])
        if l["id"].startswith("tunnel_")
    )
    style["layers"][idx:idx] = [building]


def add_transit_pois(style):
    """Rail/metro stations and bus stations, Apple's transit blue.

    Circles rather than sprite icons: the sprite set is drawn for Liberty's
    white ground and its glyphs disappear on this one. A small luminous dot
    plus a quiet label matches the surface's own mark language (venue pins,
    POI dots) instead of importing another icon system.
    """
    station_filter = [
        "all",
        ["==", ["get", "class"], "railway"],
        ["match", ["get", "subclass"],
         ["station", "subway", "light_rail"], True, False],
    ]
    bus_filter = [
        "all",
        ["==", ["get", "class"], "bus"],
        ["==", ["get", "subclass"], "bus_station"],
    ]
    layers = []
    for lid, filt, minzoom, radius in (
        ("poi_transit_rail", station_filter, 12.0, 3.2),
        ("poi_transit_bus", bus_filter, 14.5, 2.6),
    ):
        layers.append({
            "id": lid,
            "type": "circle",
            "source": "openmaptiles",
            "source-layer": "poi",
            "minzoom": minzoom,
            "filter": filt,
            "paint": {
                "circle-radius": [
                    "interpolate", ["linear"], ["zoom"],
                    minzoom, radius * 0.75, 17, radius * 1.6,
                ],
                "circle-color": TRANSIT,
                "circle-opacity": 0.9,
                "circle-stroke-width": 1,
                "circle-stroke-color": HALO,
            },
        })
        layers.append({
            "id": lid + "_label",
            "type": "symbol",
            "source": "openmaptiles",
            "source-layer": "poi",
            "minzoom": minzoom + 1.2,
            "filter": filt,
            "layout": {
                "text-field": ["get", "name:latin"],
                "text-font": ["Noto Sans Regular"],
                "text-size": 9.5,
                "text-max-width": 8,
                "text-offset": [0, 1.1],
                "text-anchor": "top",
                "text-optional": True,
            },
            "paint": {
                "text-color": TRANSIT_LABEL,
                "text-halo-color": HALO,
                "text-halo-width": 1.3,
            },
        })
    # Appended last: transit yields every collision to the place/street
    # ladder above it, so stations never crowd out a town name.
    style["layers"].extend(layers)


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

    # The state names read letterspaced upright caps in the frames; country
    # names take the same treatment one register quieter, so the two tiers
    # speak one typographic language during the descent.
    # The shaded-relief raster does not exist at globe altitude.
    #
    # It is drawn at 8% opacity beneath everything, and `blue_marble` — which
    # sits nineteen layers above it — is fully opaque for every zoom at or
    # below 5.0 (the first stop of its opacity ramp, which clamps below that).
    # So under z5 this layer contributes exactly nothing to any pixel, while
    # still costing a tile fetch per view: measured 130 KB *per tile*, which at
    # the resting globe is most of a megabyte of PNG decoded into a texture
    # nobody can see. That is paid on every cold raise of the map, at the exact
    # moment the owner is waiting for it.
    #
    # `minzoom` 5 removes the fetch where it is provably invisible and changes
    # nothing in the 5→7 band where it was actually meant to whisper.
    for layer in style["layers"]:
        if layer["id"] == "natural_earth":
            layer["minzoom"] = 5

    for layer in style["layers"]:
        if layer["id"] == "label_state":
            layer.setdefault("layout", {}).update({
                "text-font": ["Noto Sans Regular"],
                "text-transform": "uppercase",
                "text-letter-spacing": 0.18,
            })
        if layer["id"].startswith("label_country_"):
            layer.setdefault("layout", {}).update({
                "text-font": ["Noto Sans Regular"],
                "text-transform": "uppercase",
                "text-letter-spacing": 0.22,
            })

    # Park names in green at regional zoom (the frames show a handful of
    # majors — national parks, not every reserve); Liberty only labels parks
    # through the z15+ POI ladder.
    #
    # `protected_area` rides along with `national_park` because the frames
    # name both kinds: the two green labels over southern England read "The
    # Cotswolds National Landscape" and "Chilterns National Landscape", and
    # those are AONBs, which OpenMapTiles files as protected_area rather than
    # national_park. Rank 1 still holds the count down to the handful the
    # frames show rather than every designated hectare.
    style["layers"].append({
        "id": "label_park",
        "type": "symbol",
        "source": "openmaptiles",
        "source-layer": "park",
        "minzoom": 7,
        "filter": [
            "all",
            ["has", "name"],
            ["match", ["get", "class"],
             ["national_park", "protected_area"], True, False],
            ["<=", ["coalesce", ["get", "rank"], 9], 1],
        ],
        "layout": {
            "text-field": ["get", "name:latin"],
            "text-font": ["Noto Sans Regular"],
            "text-size": 10,
            "text-max-width": 7,
        },
        "paint": {
            "text-color": GREEN,
            "text-halo-color": HALO,
            "text-halo-width": 1.2,
        },
    })

    # The frames show route markers from the regional framing.
    for layer in style["layers"]:
        if layer["id"] in (
            "highway-shield-non-us",
            "highway-shield-us-interstate",
        ):
            layer["minzoom"] = 7

    # Route pills outside the US: the sprite's generic white shield becomes
    # the frames' coloured pills — M-class blue, everything else green —
    # drawn as white text in a thick rounded halo.
    non_us = next(l for l in style["layers"] if l["id"] == "highway-shield-non-us")
    non_us.pop("paint", None)
    non_us["layout"].pop("icon-image", None)
    non_us["layout"]["text-size"] = 9
    non_us["layout"]["symbol-spacing"] = 300
    non_us["paint"] = {
        "text-color": "#ffffff",
        "text-halo-width": 2.2,
        "text-halo-color": [
            "match", ["get", "class"],
            ["motorway"], PILL_BLUE,
            PILL_GREEN,
        ],
    }

    # Non-interstate US routes rendered the sprite's plain white oval — the
    # brightest mark on the surface and the single most dated-looking thing
    # on it. They join the same pill language as the rest of the world;
    # only the interstate keeps its real sprite shield, which is the mark
    # the reference frames actually show.
    for layer in style["layers"]:
        if layer["id"] == "road_shield_us":
            layer.pop("paint", None)
            layer["layout"].pop("icon-image", None)
            layer["layout"]["text-size"] = 9
            layer["layout"]["symbol-spacing"] = 350
            layer["paint"] = {
                "text-color": "#ffffff",
                "text-halo-width": 2.2,
                "text-halo-color": PILL_GREEN,
            }

    # Water: a void at the reel's regional altitude, but a readable deep
    # blue at street zoom — a black river with bright banks reads as a hole
    # in the map rather than a river.
    for layer in style["layers"]:
        if layer["id"] == "water":
            layer["paint"]["fill-color"] = [
                "interpolate", ["linear"], ["zoom"],
                9, WATER, 12, "#0a1424",
            ]

    tune_for_deep_zoom(style)
    retune_road_widths(style)
    add_earth_globe(style)
    add_buildings(style)
    add_transit_pois(style)

    glow_layers = []
    for layer in style["layers"]:
        if layer["id"] in GLOW:
            color, opacity, stops = GLOW[layer["id"]]
            glow_layers.append((layer["id"], glow_for(layer, color, opacity, stops)))
    # Each glow sits directly beneath the road block: before the first
    # casing layer of its group (road_* / bridge_*).
    for prefix in ("road", "bridge"):
        first = next(
            i for i, l in enumerate(style["layers"])
            if l["id"].startswith(prefix + "_") and l["type"] == "line"
        )
        block = [g for gid, g in glow_layers if gid.startswith(prefix + "_")]
        style["layers"][first:first] = block

    style["name"] = "Eevee Reel Map"
    json.dump(style, open(OUT, "w"), separators=(",", ":"))
    print(
        f"wrote {OUT}: {len(style['layers'])} layers, {dropped} dropped, "
        f"{touched} regraded, {len(glow_layers)} glow underlays"
    )

if __name__ == "__main__":
    sys.exit(main())
