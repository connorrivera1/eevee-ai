import { useEffect, useState } from "react";
import type {
  PresentationClaim,
  PresentationEvidence,
  RouteMapPlace,
  RouteMapScene as RouteMapSceneModel,
} from "./presentationTypes";
import {
  loadWorldBasemap,
  projectEquirectangular,
  type WorldBasemap,
} from "./worldBasemap";

/** The zoomed framing shows ~±18° of longitude across the viewport. */
const REGION_LON_SPAN_DEGREES = 36;
const REGION_SCALE = 360 / REGION_LON_SPAN_DEGREES;

const VIEW_WIDTH = 100;
const VIEW_HEIGHT = 60;
/** The 2:1 equirectangular world band sits centred in the 100×60 viewBox. */
const WORLD_BAND_TOP = (VIEW_HEIGHT - VIEW_WIDTH / 2) / 2;

interface Framing {
  scale: number;
  tx: number;
  ty: number;
}

function mapPoint(longitude: number, latitude: number): { x: number; y: number } {
  const projected = projectEquirectangular(longitude, latitude);
  return { x: projected.x, y: projected.y * 0.5 + WORLD_BAND_TOP };
}

function regionFraming(focus: RouteMapPlace): Framing {
  const centre = mapPoint(focus.longitude, focus.latitude);
  return {
    scale: REGION_SCALE,
    tx: VIEW_WIDTH / 2 - REGION_SCALE * centre.x,
    ty: VIEW_HEIGHT / 2 - REGION_SCALE * centre.y,
  };
}

const worldFraming: Framing = { scale: 1, tx: 0, ty: 0 };

function landPath(basemap: WorldBasemap): string {
  return basemap.rings
    .map(
      (ring) =>
        ring
          .map(([lon, lat], index) => {
            const point = mapPoint(lon, lat);
            return `${index === 0 ? "M" : "L"}${point.x.toFixed(2)} ${point.y.toFixed(2)}`;
          })
          .join("") + "Z",
    )
    .join("");
}

function coordsLabel(latitude: number, longitude: number): string {
  const latHemisphere = latitude >= 0 ? "N" : "S";
  const lonHemisphere = longitude >= 0 ? "E" : "W";
  return `${Math.abs(latitude).toFixed(2)}° ${latHemisphere}, ${Math.abs(
    longitude,
  ).toFixed(2)}° ${lonHemisphere}`;
}

const graticuleLongitudes = [-180, -150, -120, -90, -60, -30, 0, 30, 60, 90, 120, 150, 180];
const graticuleLatitudes = [-90, -60, -30, 0, 30, 60, 90];

export function RouteMapScene({
  scene,
  claimsById,
  evidenceById,
  paused = false,
}: {
  scene: RouteMapSceneModel;
  claimsById: ReadonlyMap<string, PresentationClaim>;
  evidenceById: ReadonlyMap<string, PresentationEvidence>;
  paused?: boolean;
}) {
  const [framed, setFramed] = useState(false);
  const [basemap, setBasemap] = useState<WorldBasemap | null>(null);

  useEffect(() => {
    // Let the world framing commit a frame, then flip to the region framing
    // so the CSS transition runs the zoom reel. Under prefers-reduced-motion
    // the transition duration is zeroed in CSS, so the same flip is an
    // instant snap to the final framing rather than an animation.
    const frame = requestAnimationFrame(() => setFramed(true));
    return () => cancelAnimationFrame(frame);
  }, []);

  useEffect(() => {
    let cancelled = false;
    void loadWorldBasemap().then((result) => {
      if (!cancelled && result !== null) {
        setBasemap(result);
      }
    });
    return () => {
      cancelled = true;
    };
  }, []);

  const places = scene.data.places;
  const focus = places.find((place) => place.focus) ?? places[0];
  const focusPoint = mapPoint(focus.longitude, focus.latitude);
  const framing = framed ? regionFraming(focus) : worldFraming;
  const zoomTransform = `translate(${framing.tx}px, ${framing.ty}px) scale(${framing.scale})`;

  const focusClaim = claimsById.get(focus.claimId);
  const focusEvidence = focusClaim?.evidenceIds
    .map((evidenceId) => evidenceById.get(evidenceId))
    .find((item) => item !== undefined);

  const className = [
    "spatial-scene-content",
    "spatial-route-map",
    paused ? "is-paused" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={className}>
      <p className="spatial-scene-lede">
        {places.length === 1
          ? `${focus.name}, ${focus.region}.`
          : `${focus.name}, ${focus.region}, plus ${places.length - 1} other ${
              places.length === 2 ? "match" : "matches"
            }.`}
      </p>
      <svg
        className="route-map-svg"
        viewBox={`0 0 ${VIEW_WIDTH} ${VIEW_HEIGHT}`}
        preserveAspectRatio="xMidYMid meet"
        role="img"
        aria-label={`Map of ${focus.name}, ${focus.region}`}
      >
        <g className="route-map-zoom" style={{ transform: zoomTransform }}>
          <g className="route-map-graticule" aria-hidden="true">
            {graticuleLongitudes.map((lon) => {
              const x = mapPoint(lon, 0).x;
              return (
                <line
                  key={`lon-${lon}`}
                  x1={x}
                  y1={WORLD_BAND_TOP}
                  x2={x}
                  y2={VIEW_HEIGHT - WORLD_BAND_TOP}
                  vectorEffect="non-scaling-stroke"
                />
              );
            })}
            {graticuleLatitudes.map((lat) => {
              const y = mapPoint(0, lat).y;
              return (
                <line
                  key={`lat-${lat}`}
                  x1={0}
                  y1={y}
                  x2={VIEW_WIDTH}
                  y2={y}
                  vectorEffect="non-scaling-stroke"
                />
              );
            })}
          </g>
          {basemap !== null && (
            <path
              className="route-map-land"
              d={landPath(basemap)}
              fillRule="evenodd"
              vectorEffect="non-scaling-stroke"
            />
          )}
          {places
            .filter((place) => !place.focus)
            .map((place) => {
              const point = mapPoint(place.longitude, place.latitude);
              return (
                <line
                  key={`link-${place.placeId}`}
                  className="route-map-link"
                  x1={point.x}
                  y1={point.y}
                  x2={focusPoint.x}
                  y2={focusPoint.y}
                  vectorEffect="non-scaling-stroke"
                />
              );
            })}
        </g>
        {places.map((place) => {
          const point = mapPoint(place.longitude, place.latitude);
          const x = framing.tx + framing.scale * point.x;
          const y = framing.ty + framing.scale * point.y;
          return (
            <g
              key={place.placeId}
              className={`route-map-node${place.focus ? " is-focus" : ""}`}
              style={{ transform: `translate(${x}px, ${y}px)` }}
            >
              <circle className="route-map-halo" r={place.focus ? 2.6 : 1.8} />
              <circle className="route-map-dot" r={place.focus ? 1.1 : 0.75} />
              {place.focus && (
                <g className="route-map-callout">
                  <line x1={1.6} y1={-1.6} x2={4.6} y2={-4.6} />
                  <text className="route-map-label" x={5.2} y={-5.4}>
                    {place.name}
                  </text>
                  <text className="route-map-label-region" x={5.2} y={-2.6}>
                    {place.region}
                  </text>
                  <text className="route-map-label-coords" x={5.2} y={0}>
                    {coordsLabel(place.latitude, place.longitude)}
                  </text>
                </g>
              )}
            </g>
          );
        })}
      </svg>
      <p className="spatial-scene-meta">
        {focusEvidence !== undefined
          ? `Geocoded by ${focusEvidence.source} · ${focusEvidence.observedAt}`
          : "Geocode evidence unavailable"}
        {basemap !== null
          ? ` · Basemap ${basemap.source}`
          : " · No land outline loaded"}
      </p>
    </div>
  );
}
