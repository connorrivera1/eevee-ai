/**
 * Lazy loader for the bundled public-domain land outline the route map draws
 * under its nodes. The geometry is decorative context only — it asserts
 * nothing about the owner's request, and when it cannot be loaded the scene
 * simply renders without land rather than substituting anything.
 */

export interface WorldBasemap {
  source: string;
  rings: [number, number][][];
}

const WORLD_BASEMAP_URL = "/hud/world-land-110m.json";

let cached: Promise<WorldBasemap | null> | null = null;

function isRing(value: unknown): value is [number, number][] {
  return (
    Array.isArray(value) &&
    value.every(
      (point) =>
        Array.isArray(point) &&
        point.length === 2 &&
        typeof point[0] === "number" &&
        Number.isFinite(point[0]) &&
        typeof point[1] === "number" &&
        Number.isFinite(point[1]),
    )
  );
}

function isWorldBasemap(value: unknown): value is WorldBasemap {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return false;
  }
  const record = value as { source?: unknown; rings?: unknown };
  return (
    typeof record.source === "string" &&
    Array.isArray(record.rings) &&
    record.rings.every(isRing)
  );
}

async function fetchWorldBasemap(): Promise<WorldBasemap | null> {
  try {
    if (typeof fetch !== "function") {
      return null;
    }
    const response = await fetch(WORLD_BASEMAP_URL);
    if (!response.ok) {
      return null;
    }
    const payload: unknown = await response.json();
    return isWorldBasemap(payload) ? payload : null;
  } catch {
    return null;
  }
}

/**
 * Fetches the basemap on first call and caches the result in-module. A failed
 * load resolves null (and clears the cache so a later scene may retry); it is
 * never an error the scene has to handle beyond drawing no land.
 */
export function loadWorldBasemap(): Promise<WorldBasemap | null> {
  if (cached === null) {
    cached = fetchWorldBasemap().then((result) => {
      if (result === null) {
        cached = null;
      }
      return result;
    });
  }
  return cached;
}

/**
 * Equirectangular projection into percent space: longitude -180..180 maps to
 * x 0..100 and latitude 90..-90 maps to y 0..100.
 */
export function projectEquirectangular(
  lon: number,
  lat: number,
): { x: number; y: number } {
  return {
    x: ((lon + 180) / 360) * 100,
    y: ((90 - lat) / 180) * 100,
  };
}
