// Fixture builder for tests and the DEV preview flow ONLY (driven through
// window.__EEVEE_DEV__.setAmbientSnapshot in a plain browser). Every value is
// obviously fictional; nothing here may ever ship as a default or stand in
// for live data in a real render path.
import type { AmbientHudSnapshot } from "./ambientHud";

const FIXTURE_GENERATED_AT_UNIX_MS = 1_750_000_000_000;

export function buildAmbientHudFixture(
  overrides: Partial<AmbientHudSnapshot> = {},
): AmbientHudSnapshot {
  return {
    revision: 1,
    generated_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
    trust: "untrusted_external",
    market: {
      status: { state: "live" },
      instruments: [
        {
          instrument_id: "sp500",
          label: "S&P 500",
          source: "Fixture Exchange",
          currency: "USD",
          price: 5000.42,
          previous_close: 4979.5,
          change_percent: 0.42,
          series: [4979.5, 4986.1, 4991.8, 4988.3, 4995.6, 5000.42],
          series_start_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 6 * 60 * 60_000,
          series_end_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
        },
        {
          instrument_id: "dow",
          label: "Dow Jones",
          source: "Fixture Exchange",
          currency: "USD",
          price: 40123.45,
          previous_close: 40541.1,
          change_percent: -1.03,
          series: [40541.1, 40498.7, 40390.2, 40244.9, 40123.45],
          series_start_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 6 * 60 * 60_000,
          series_end_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
        },
        {
          instrument_id: "nasdaq",
          label: "NASDAQ",
          source: "Fixture Exchange",
          currency: "USD",
          price: 18000.0,
          previous_close: 18000.0,
          change_percent: 0,
          series: [18000.0, 18000.0, 18000.0],
          series_start_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 6 * 60 * 60_000,
          series_end_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
        },
        {
          instrument_id: "btc_usd",
          label: "BTC / USD",
          source: "Fixture Crypto Desk",
          currency: "USD",
          price: 101234.56,
          previous_close: 99110.2,
          change_percent: 2.14,
          series: [99110.2, 99870.4, 100455.9, 101234.56],
          series_start_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 6 * 60 * 60_000,
          series_end_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
        },
      ],
    },
    news: {
      status: { state: "live" },
      items: [
        {
          title: "Fixture probe reaches imaginary comet",
          summary: "A wholly fictional mission report used for HUD preview.",
          source: "Fixture Wire",
          published_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 15 * 60_000,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          story_id: "fixture-story-1",
        },
        {
          title: "Placeholder markets close mixed in fixture land",
          summary: "Invented summary text exercising the ticker layout.",
          source: "Fixture Wire",
          published_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 45 * 60_000,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          story_id: "fixture-story-2",
        },
        {
          title: "Third fixture headline for cycling coverage",
          summary: "Deterministic fictional item so the rotation is testable.",
          source: "Fixture Gazette",
          published_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS - 90 * 60_000,
          fetched_at_unix_ms: FIXTURE_GENERATED_AT_UNIX_MS,
          story_id: "fixture-story-3",
        },
      ],
    },
    media: {
      stream_url: "https://stream.example.invalid/fixture/master.m3u8",
      stream_label: "Fixture Broadcast",
      source: "Fixture Media",
    },
    ...overrides,
  };
}
