import type { GeocodeResponse, GeocodedPlace } from "../ambientHud";
import {
  parsePresentationPlan,
  type PresentationClaim,
  type PresentationEvidence,
  type PresentationPlan,
  type RouteMapPlace,
} from "./presentationTypes";

/** The most places a route map will draw before it ignores the rest. */
export const MAX_ROUTE_MAP_PLACES = 5;

/**
 * Owner-typed travel shapes, anchored to the whole utterance. Each pattern
 * captures a trailing destination and nothing else; text that merely mentions
 * travel somewhere inside a sentence does not match.
 */
const travelIntentPatterns: RegExp[] = [
  /^(?:book|find|get) me a flight to (.+)$/i,
  /^fly(?:ing)? to (.+)$/i,
  /^flights? to (.+)$/i,
  /^travel to (.+)$/i,
  /^trip to (.+)$/i,
  /^route to (.+)$/i,
  /^drive to (.+)$/i,
  /^directions to (.+)$/i,
  /^(?:show|pull up)(?: me)?(?: a| the)? map of (.+)$/i,
];

/**
 * True with the destination when the owner asked a travel-shaped question.
 *
 * Deliberately a narrow anchored-pattern allowlist, matching how schedule
 * briefings are recognised. False negatives are fine; false positives are
 * not — untrusted text must never steer the presentation surface, so this
 * runs only on the owner's own command-dock input.
 */
export function detectTravelIntent(
  text: string,
): { destination: string } | null {
  const normalized = text.trim().replace(/\s+/g, " ");
  for (const pattern of travelIntentPatterns) {
    const match = normalized.match(pattern);
    if (match === null) {
      continue;
    }
    const destination = match[1].replace(/[.!?,;:]+$/, "").trim();
    if (
      destination.length < 2 ||
      destination.length > 80 ||
      !/\p{L}/u.test(destination)
    ) {
      return null;
    }
    return { destination };
  }
  return null;
}

function planToken(value: string): string {
  const token = value.replace(/[^A-Za-z0-9]/g, "");
  return token.length > 0 ? token.slice(0, 64) : "observed";
}

/**
 * The geocoder's admin1/country display text, or an explicit statement that
 * the source reported none — never an invented region.
 */
function regionLabel(place: GeocodedPlace): string {
  const parts = [place.admin1, place.country].filter(
    (part): part is string => typeof part === "string" && part.trim().length > 0,
  );
  return parts.length > 0 ? parts.join(", ") : "region unreported";
}

function evidenceSummary(place: GeocodedPlace): string {
  const parts = [
    `${place.name}, ${regionLabel(place)} at ${place.latitude}, ${place.longitude}`,
  ];
  if (place.timezone !== undefined && place.timezone.trim().length > 0) {
    parts.push(`timezone ${place.timezone}`);
  }
  if (place.population !== undefined) {
    parts.push(`population ${place.population}`);
  }
  return `${parts.join("; ")}.`;
}

/**
 * Builds a route map presentation from a real geocoder response.
 *
 * Every drawn place is a geocoder observation bound to a claim and to the
 * evidence record that observed it. Returns null when the geocoder found
 * nothing, so the caller falls back to an ordinary answer instead of
 * presenting an empty map. The finished plan is run back through the wire
 * parser, so a builder bug fails closed rather than reaching the stage.
 */
export function buildRouteMapPresentationPlan(
  destination: string,
  geocode: GeocodeResponse,
  nowMs: number,
): PresentationPlan | null {
  const observed = geocode.places.slice(0, MAX_ROUTE_MAP_PLACES);
  if (observed.length === 0) {
    return null;
  }

  const places: RouteMapPlace[] = observed.map((place, index) => ({
    placeId: `place-${index}-${planToken(place.name)}`,
    claimId: `claim-place-${index}-${planToken(place.name)}`,
    name: place.name,
    region: regionLabel(place),
    latitude: place.latitude,
    longitude: place.longitude,
    focus: index === 0,
  }));

  const claims: PresentationClaim[] = places.map((place) => ({
    id: place.claimId,
    label: place.name,
    statement: `${place.name}, ${place.region} is at ${place.latitude}, ${place.longitude}.`,
    verification: "confirmed",
    health: "healthy",
    evidenceIds: [`evidence-${place.placeId}`],
  }));

  const evidence: PresentationEvidence[] = observed.map((place, index) => ({
    id: `evidence-${places[index].placeId}`,
    kind: "geocode",
    label: place.name,
    summary: evidenceSummary(place),
    verification: "confirmed",
    basis: "direct",
    source: "Open-Meteo Geocoding",
    observedAt: new Date(geocode.fetched_at_unix_ms).toISOString(),
    artifactAvailable: false,
  }));

  const sceneId = "scene-route-map";
  const claimIds = claims.map((claim) => claim.id);
  const focus = places[0];

  const rawPlan = {
    schemaVersion: 1,
    id: `plan-route-${planToken(destination)}-${geocode.fetched_at_unix_ms}`,
    title: `Route to ${destination}`,
    scopeLabel: "Geocoded destination",
    generatedAt: new Date(nowMs).toISOString(),
    sourceRevision: null,
    evidence,
    claims,
    scenes: [
      {
        id: sceneId,
        type: "route_map",
        title: `Route to ${destination}`,
        claimIds,
        data: {
          query: destination,
          places,
        },
      },
    ],
    relationships: [],
    narration: [
      {
        id: "narration-route-map",
        sceneId,
        text:
          places.length === 1
            ? `${focus.name}, ${focus.region} located at ${focus.latitude}, ${focus.longitude}.`
            : `${focus.name}, ${focus.region} located; ${places.length - 1} other ${
                places.length === 2 ? "match" : "matches"
              } shown.`,
        claimIds,
      },
    ],
    supportingViews: [],
  };

  // The wire parser forbids kindLabel, same as the schedule plan; parse the
  // wire shape and re-attach the local-only label afterwards. A plan the
  // parser rejects never reaches the stage.
  let parsed: PresentationPlan;
  try {
    parsed = parsePresentationPlan(rawPlan);
  } catch {
    return null;
  }
  return { ...parsed, kindLabel: "Route map" };
}
