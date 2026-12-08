/**
 * Turning a places lookup into pins on the map.
 *
 * The owner asked for this directly: "when it looks up food and restaurants and
 * stuff too, it can take me to the map with the location, show me reviews,
 * hours, etc." The lookup itself already existed and already returned ratings,
 * open state and coordinates — what was missing was anything that carried the
 * answer to the screen. `eevee.places.search` returned JSON to the model, the
 * model read it aloud, and the map never heard about it.
 *
 * The Rust side emits `eevee://places-found` after a successful lookup (see
 * `conversation_tools::surface_projection`). This module is the pure half: it
 * decides what a venue pin says and refuses the ones that cannot be drawn
 * honestly, so those decisions are testable without a map or a network.
 *
 * # Untrusted
 *
 * Every string here — the name, the address, the opening-hours expression — was
 * written by a third party and arrives tagged as such. It is drawn as text and
 * never treated as instruction. Nothing in this file interprets it; the hours
 * expression in particular is passed through exactly as written, for the reason
 * `places::PlaceDetail::opening_hours` gives at length: half-parsing
 * `"Mo-Su 11:00-02:00"` into "closes at 2am today" is precisely the kind of
 * invented fact the codebase refuses to ship.
 */

import type { MapPin } from "./mapSceneModel";

/** The Tauri event the app emits when a lookup found something to draw. */
export const PLACES_SURFACE_EVENT = "eevee://places-found";

/** One result, as `outside_world::place_json` serializes it. */
export interface FoundPlace {
  name: string;
  address?: string | null;
  rating?: number | null;
  rating_count?: number | null;
  /** Already phrased by the Rust side — "4.6 from 1204". */
  rating_phrase?: string | null;
  /** `null` means the provider did not say. Never conflated with `false`. */
  open_now?: boolean | null;
  category?: string | null;
  latitude?: number | null;
  longitude?: number | null;
  detail?: {
    opening_hours_text?: string | null;
    phone?: string | null;
    website?: string | null;
    cuisine?: string | null;
  } | null;
}

export interface PlacesSurface {
  query: string;
  places: FoundPlace[];
}

function isFiniteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

/**
 * The line under a venue's name: whether it is open, and what it scores.
 *
 * Returns `null` when neither is known, so the caption is one line instead of
 * an empty second one. Silence about a rating is not a claim; "unrated" reads
 * as a finding, and "closed" when the provider simply did not say would send
 * him across town for nothing.
 */
export function venueSubtitle(place: FoundPlace): string | null {
  const parts: string[] = [];
  if (place.open_now === true) parts.push("Open now");
  else if (place.open_now === false) parts.push("Closed");
  // `undefined`/`null` deliberately contributes nothing at all.

  const hours = place.detail?.opening_hours_text?.trim();
  if (hours) parts.push(hours);

  const rating = place.rating_phrase?.trim()
    || (isFiniteNumber(place.rating) ? place.rating.toFixed(1) : "");
  if (rating) parts.push(`★ ${rating}`);

  return parts.length > 0 ? parts.join(" · ") : null;
}

/**
 * Pins for everything the provider actually located.
 *
 * A result without coordinates is dropped rather than placed at 0,0 — which is
 * in the Gulf of Guinea, and a restaurant confidently pinned in the Atlantic is
 * a worse answer than one that is merely spoken. The Rust side filters these
 * too; doing it again here is not redundancy but the same rule stated where the
 * pin is actually built, so a future caller that skips the bridge cannot
 * produce a dishonest pin.
 *
 * Precision is `venue` because the coordinate came from the venue's own record
 * rather than from geocoding its name — see `PinPrecision`, where that
 * distinction is the whole reason the tier exists.
 */
export function pinsFromPlaces(places: readonly FoundPlace[]): MapPin[] {
  const pins: MapPin[] = [];
  places.forEach((place, index) => {
    const { latitude, longitude } = place;
    if (!isFiniteNumber(latitude) || !isFiniteNumber(longitude)) return;
    // Out-of-range coordinates are a provider fault, not something to clamp:
    // clamping invents a location, and the honest response is no pin.
    if (Math.abs(latitude) > 90 || Math.abs(longitude) > 180) return;
    const name = place.name?.trim();
    if (!name) return;
    pins.push({
      id: `venue-${index}-${name.toLowerCase().replace(/[^a-z0-9]+/gu, "-")}`,
      latitude,
      longitude,
      label: name,
      time: venueSubtitle(place),
      precision: "venue",
      // What the coordinate is *of*. The address when there is one, because
      // that is the thing the owner would type into a car.
      place_name: place.address?.trim() || name,
    });
  });
  return pins;
}

/**
 * Read the event payload, or `null` if it is not one we can draw.
 *
 * Defensive because this crosses a process boundary: the payload is shaped by
 * Rust, but a version skew between a running app and a reloaded window is
 * ordinary, and the failure should be "no map" rather than a thrown exception
 * inside an event listener where nothing would catch it.
 */
export function parsePlacesSurface(payload: unknown): PlacesSurface | null {
  if (typeof payload !== "object" || payload === null) return null;
  const record = payload as { query?: unknown; places?: unknown };
  if (!Array.isArray(record.places) || record.places.length === 0) return null;
  const query = typeof record.query === "string" ? record.query : "";
  const places = record.places.filter(
    (place): place is FoundPlace =>
      typeof place === "object" && place !== null && typeof (place as FoundPlace).name === "string",
  );
  if (places.length === 0) return null;
  return { query, places };
}
