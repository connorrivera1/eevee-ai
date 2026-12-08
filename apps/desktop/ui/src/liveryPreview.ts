/*
 * DEV-only visual-review harness for the livery pass.
 *
 * The dense surfaces — the broadcast wall, the widget layer, the command
 * dial — only render once real data has arrived, so outside the Tauri shell
 * every one of them is an "unavailable" dock item and none of their chrome
 * can be reviewed. This wires the app's own fixture builders into the app's
 * own `window.__EEVEE_DEV__` harness so a plain browser can raise them.
 *
 * It changes nothing about how the app runs: the module is imported only
 * under `import.meta.env.DEV` (see `main.tsx`), and every value it feeds in
 * comes from the existing fixture builders, which already carry the rule
 * that nothing in them may stand in for live data in a real render path.
 *
 * Usage from a driver script, once the app has mounted:
 *
 *   await window.__EEVEE_PREVIEW__.hud()     // broadcast wall with markets
 *   await window.__EEVEE_PREVIEW__.widgets() // the ambient widget wall
 */
import { buildAmbientHudFixture } from "./ambientHudFixture";
import { buildMissionControlFixture } from "./missionControlFixture";
import { buildTodayPlanFixture } from "./todayFixture";
import { buildCalendarAgendaFixture } from "./calendarFixture";
import { buildOpsJobsFixture } from "./opsFixture";
import { buildMemoryRoomFixture } from "./memoryRoomFixture";
import { buildControlsFixture } from "./controlsFixture";

declare global {
  interface Window {
    __EEVEE_PREVIEW__?: {
      snapshot: () => void;
      ambient: () => void;
      hud: () => Promise<void>;
      widgets: () => Promise<void>;
      view: (view: string) => void;
      today: () => Promise<void>;
      calendar: () => Promise<void>;
      ops: () => Promise<void>;
      memoryRoom: () => Promise<void>;
      controls: () => Promise<void>;
    };
  }
}

const settle = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export function installLiveryPreview(): void {
  const harness = () =>
    (window.__EEVEE_DEV__ ?? {}) as NonNullable<Window["__EEVEE_DEV__"]>;

  window.__EEVEE_PREVIEW__ = {
    snapshot: () => harness().setSnapshot?.(buildMissionControlFixture()),
    ambient: () => harness().setAmbientSnapshot?.(buildAmbientHudFixture()),
    view: (view) =>
      harness().setView?.(view as Parameters<
        NonNullable<NonNullable<Window["__EEVEE_DEV__"]>["setView"]>
      >[0]),
    hud: async () => {
      harness().setSnapshot?.(buildMissionControlFixture());
      harness().setAmbientSnapshot?.(buildAmbientHudFixture());
      await settle(120);
      harness().setView?.("news");
      await settle(900);
    },
    today: async () => {
      harness().setTodayPlan?.(buildTodayPlanFixture());
      await settle(120);
      harness().setView?.("today");
      await settle(700);
    },
    calendar: async () => {
      // The grid's columns are the REAL week (the owner's requirement), so
      // epoch-pinned fixture events fall outside it and the review shows an
      // empty grid. This flow re-anchors the fixture's events around the
      // live clock — review staging only; the fixture builder itself stays
      // deterministic for tests.
      const now = new Date();
      const day = (offset: number, hour: number, minute = 0) => {
        const at = new Date(now);
        at.setDate(at.getDate() + offset);
        at.setHours(hour, minute, 0, 0);
        return at.getTime();
      };
      harness().setCalendarAgenda?.(
        buildCalendarAgendaFixture({
          fetched_at_unix_ms: now.getTime(),
          events: [
            {
              id: "fixture-standup",
              title: "Fixture standup",
              calendar: "Fixture Work",
              starts_at_unix_ms: day(0, 9, 30),
              ends_at_unix_ms: day(0, 10, 0),
              location: null,
              all_day: false,
              source: "eventkit",
            },
            {
              id: "fixture-dentist",
              title: "Fixture dentist",
              calendar: "Fixture Home",
              starts_at_unix_ms: day(0, 14, 45),
              ends_at_unix_ms: day(0, 15, 30),
              location: "Fixture Dental, Pier 9",
              all_day: false,
              source: "eventkit",
            },
            {
              id: "fixture-review",
              title: "Fixture listing review",
              calendar: "Fixture Work",
              starts_at_unix_ms: day(1, 11, 0),
              ends_at_unix_ms: day(1, 12, 0),
              location: null,
              all_day: false,
              source: "eventkit",
            },
            {
              id: "fixture-fair",
              title: "Fixture harbour fair",
              calendar: "Fixture Home",
              starts_at_unix_ms: day(2, 0, 0),
              ends_at_unix_ms: day(3, 0, 0),
              location: null,
              all_day: true,
              source: "eventkit",
            },
            {
              id: "plan:fixture-deep-work",
              title: "Deep work: fixture registry",
              calendar: "Eevee's plan",
              starts_at_unix_ms: day(0, 10, 0),
              ends_at_unix_ms: day(0, 12, 30),
              location: null,
              all_day: false,
              source: "eevee_suggestion",
            },
            {
              id: "plan:fixture-replies",
              title: "Batched fixture replies",
              calendar: "Eevee's plan",
              starts_at_unix_ms: day(0, 16, 0),
              ends_at_unix_ms: day(0, 17, 0),
              location: null,
              all_day: false,
              source: "eevee_suggestion",
            },
          ],
        }),
      );
      await settle(120);
      harness().setView?.("calendar");
      await settle(700);
    },
    ops: async () => {
      harness().setCrewJobs?.(buildOpsJobsFixture());
      await settle(120);
      harness().setView?.("ops");
      await settle(700);
    },
    memoryRoom: async () => {
      harness().setSnapshot?.({
        ...buildMissionControlFixture(),
        memory_records: buildMemoryRoomFixture().records,
        memory_settings: buildMemoryRoomFixture().settings,
      });
      await settle(120);
      harness().setView?.("memory");
      await settle(700);
    },
    controls: async () => {
      const fixture = buildControlsFixture();
      harness().setSnapshot?.({
        ...buildMissionControlFixture(),
        ...fixture.snapshot,
        scheduling: fixture.scheduling,
      });
      await settle(120);
      harness().setView?.("settings");
      await settle(700);
    },
    widgets: async () => {
      harness().setAmbientSnapshot?.(buildAmbientHudFixture());
      await settle(120);
      // Obviously-fictional article panels, on the same contract the fixture
      // builders carry: this is review chrome and must never read as data.
      harness().openWidgets?.([
        {
          kind: "article",
          id: "fixture-widget-1",
          title: "Fixture probe reaches imaginary comet",
          subtitle: "Fixture Wire",
          source: "Fixture Wire",
          url: "https://example.invalid/fixture-1",
          body: "A fixture dispatch, filed by nobody, about nothing.",
          published_at_unix_ms: 1_750_000_000_000,
        },
        {
          kind: "note",
          id: "fixture-widget-2",
          title: "Fixture note",
          subtitle: "Fixture desk",
          lines: [
            "A second fixture panel, so the wall lays out as a wall.",
            "Note panels carry `lines`, not `body`.",
          ],
        },
        {
          kind: "article",
          id: "fixture-widget-3",
          title: "Fixture exchange closes flat on fixture volume",
          subtitle: "Fixture Markets",
          source: "Fixture Markets",
          url: "https://example.invalid/fixture-3",
          body: "The fixture index finished the fixture session unchanged.",
          published_at_unix_ms: 1_750_000_000_000,
        },
      ]);
      await settle(700);
    },
  };
}
