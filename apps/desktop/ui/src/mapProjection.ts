// Where a place is on screen, right now.
//
// The panel wall launches its entrances from the point on the map the story
// is about, which means asking the live camera to turn a longitude and
// latitude into a pixel. Only `MapScene` holds the MapLibre instance, and
// exactly one map surface is ever mounted, so the scene registers its
// projector here when the engine loads and clears it on teardown; anything
// that needs a screen point asks this module instead of threading a ref
// through every caller of the wall.
//
// Deliberately a registry and never a cache: the camera is in motion for
// seconds at a time, so a stored point is stale the frame after it is taken.
//
// Null is the ordinary answer, not an error. The map is one of five surfaces
// and the wall floats over all of them, so most of the time there is no
// camera to ask — and a panel with no spatial origin simply keeps the plain
// entrance rather than being launched from a guess.

/** A point in viewport pixels, origin top-left. */
export interface MapPoint {
  x: number;
  y: number;
}

export interface MapCoordinate {
  latitude: number;
  longitude: number;
}

/**
 * Turns a coordinate into a viewport pixel, or null when the camera cannot
 * place it. Implemented by the map surface; see `registerMapProjector`.
 */
export type MapProjector = (coordinate: MapCoordinate) => MapPoint | null;

let projector: MapProjector | null = null;

/**
 * Called by the map surface: with a projector once its engine is live, and
 * with null on teardown. Clearing on teardown is not optional — a projector
 * closed over a disposed map answers with numbers that mean nothing.
 */
export function registerMapProjector(next: MapProjector | null): void {
  projector = next;
}

export function projectOnMap(coordinate: MapCoordinate): MapPoint | null {
  if (projector === null) return null;
  try {
    return projector(coordinate);
  } catch {
    // A projector that outlived its map must not take the wall down with it;
    // the panel opens without a spatial origin, which is only less pretty.
    return null;
  }
}
