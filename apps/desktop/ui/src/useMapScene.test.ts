/**
 * The departure contract: the promise resolves when the destination is
 * confirmed, not when the venue lookup settles.
 *
 * This is the contract the presentation bridge's acknowledgement rides on.
 * `show_surface {action:"show_map", place:"Tokyo"}` failed live
 * (repair-5fe017900ab941c48893617f7685399d) because `goTo` awaited
 * `loadVenues` before resolving: three Overpass mirrors at up to six seconds
 * each is eighteen seconds worst case, against the executor's twelve-second
 * ack deadline — so a throttled Overpass turned a map that was already up and
 * flying into "The window did not confirm that surface in time", on the first
 * ask and again on the retry.
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import type { MapStatus } from "./mapSceneModel";

// MapLibre never loads under node, and the warm-map aim is a silent no-op
// without an engine anyway; mocking it keeps maplibre-gl out of the import
// graph entirely.
vi.mock("./mapEngine", () => ({ aimWarmMap: () => {} }));

import {
  __resetGeocodeCacheForTests,
  departFor,
  GEOCODE_TIMEOUT_MS,
} from "./useMapScene";

/** Structurally faithful Open-Meteo answer for Tokyo. */
const TOKYO_PAYLOAD = {
  results: [
    {
      id: 1850144,
      name: "Tokyo",
      country: "Japan",
      latitude: 35.6895,
      longitude: 139.69171,
      timezone: "Asia/Tokyo",
      population: 8_336_599,
    },
  ],
};

function okJson(payload: unknown) {
  return Promise.resolve({
    ok: true,
    status: 200,
    json: () => Promise.resolve(payload),
  });
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
  __resetGeocodeCacheForTests();
});

describe("departFor", () => {
  it("resolves once the destination is confirmed, however long venues take", async () => {
    let venueLookups = 0;
    vi.stubGlobal("fetch", (_url: string, init?: { method?: string }) => {
      if (init?.method === "POST") {
        venueLookups += 1;
        // A throttled Overpass: the request simply never answers. The old
        // code awaited this, so this test would hang past its own timeout.
        return new Promise<never>(() => {});
      }
      return okJson(TOKYO_PAYLOAD);
    });
    vi.stubGlobal("window", { setTimeout: () => 0, clearTimeout: () => {} });

    const statuses: MapStatus[] = [];
    const requestRef = { current: 0 };
    const found = await departFor(
      "Tokyo",
      requestRef,
      () => {},
      () => {},
      (status) => statuses.push(status),
    );

    expect(found?.name).toBe("Tokyo");
    // The camera is moving and the ack can go back; venues are still pending.
    expect(statuses.map((s) => s.state)).toEqual(["locating", "flying"]);
    // The bonus was still asked for — deferred, not dropped.
    expect(venueLookups).toBe(1);
  });

  it("calls off a geocoder that never answers, with a speakable reason", async () => {
    // The other unbounded cost on the ack's critical path: the geocode fetch
    // had no timeout at all, so a hung geocoder held the ack open past its
    // twelve-second deadline on the first try and the retry alike.
    vi.useFakeTimers();
    vi.stubGlobal(
      "fetch",
      (_url: string, init?: { signal?: AbortSignal }) =>
        new Promise<never>((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () =>
            reject(new DOMException("aborted", "AbortError")),
          );
        }),
    );
    const statuses: MapStatus[] = [];
    const pending = departFor(
      "Tokyo",
      { current: 0 },
      () => {},
      () => {},
      (status) => statuses.push(status),
    );
    await vi.advanceTimersByTimeAsync(GEOCODE_TIMEOUT_MS + 1);
    const found = await pending;

    expect(found).toBeNull();
    const last = statuses.at(-1);
    expect(last?.state).toBe("failed");
    expect(last?.state === "failed" && last.reason).toContain(
      "did not answer within 8 seconds",
    );
  });

  it("keeps the geocode bound inside the executor's ack deadline", () => {
    // The presentation bridge reports "did not confirm in time" at twelve
    // seconds. A bound past that would reintroduce the misdiagnosis silently.
    expect(GEOCODE_TIMEOUT_MS).toBeLessThan(12_000);
  });

  it("still reports a geocoder failure instead of resolving a place", async () => {
    vi.stubGlobal("fetch", () =>
      Promise.resolve({ ok: false, status: 503, json: () => Promise.resolve({}) }),
    );
    const statuses: MapStatus[] = [];
    const found = await departFor(
      "London",
      { current: 0 },
      () => {},
      () => {},
      (status) => statuses.push(status),
    );
    expect(found).toBeNull();
    expect(statuses.at(-1)?.state).toBe("failed");
  });

  it("still reports a miss as not found", async () => {
    vi.stubGlobal("fetch", () => okJson({ results: [] }));
    const statuses: MapStatus[] = [];
    const found = await departFor(
      "Atlantis",
      { current: 0 },
      () => {},
      () => {},
      (status) => statuses.push(status),
    );
    expect(found).toBeNull();
    expect(statuses.at(-1)?.state).toBe("not_found");
  });
});
