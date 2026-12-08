import { describe, expect, it, vi } from "vitest";
import {
  applyPresentationRequest,
  parsePresentationRequest,
  type PresentationSurfaces,
} from "./usePresentationRequests";

function surfaces(overrides: Partial<PresentationSurfaces> = {}): PresentationSurfaces {
  return {
    setChatWidget: vi.fn(async () => true),
    setMusicWidget: vi.fn(async () => true),
    showCamera: vi.fn(async () => true),
    showNews: vi.fn(async () => true),
    showMap: vi.fn(async () => true),
    showChart: vi.fn(async () => true),
    openArticle: vi.fn(async () => true),
    showCoverage: vi.fn(async () => true),
    showRoute: vi.fn(async () => true),
    showMoreCoverage: vi.fn(async () => true),
    compose: vi.fn(async () => true),
    showMediaWall: vi.fn(async () => true),
    showSchedule: vi.fn(async () => true),
    showProjectStatus: vi.fn(async () => true),
    showArchitecture: vi.fn(async () => true),
    showWorkspace: vi.fn(async () => true),
    dismiss: vi.fn(async () => true),
    ...overrides,
  };
}

describe("show_news", () => {
  it("is a view change the runtime accepts", () => {
    // The action that was missing. Without it "pull up the news" had no tool
    // that could satisfy it, so Eevee reached for `application.open` and
    // launched Apple News — the only thing in her list that could put news in
    // front of him, and exactly not what he asked for.
    const parsed = parsePresentationRequest({
      request_id: "n1",
      action: { action: "show_news", place: null, section: null, subject: null },
    });
    expect(parsed).not.toBeNull();
    expect(parsed?.action.action).toBe("show_news");
  });

  it("raises her own rundown and says it did", async () => {
    const showNews = vi.fn(async () => true);
    const result = await applyPresentationRequest(
      { request_id: "n2", action: { action: "show_news", place: null, section: null, subject: null } },
      surfaces({ showNews }),
    );
    expect(showNews).toHaveBeenCalledOnce();
    expect(result).toEqual({ shown: true });
  });

  it("reports honestly when the rundown is not ready", async () => {
    const result = await applyPresentationRequest(
      { request_id: "n3", action: { action: "show_news", place: null, section: null, subject: null } },
      surfaces({ showNews: vi.fn(async () => false) }),
    );
    expect(result.shown).toBe(false);
    expect(result.reason).toContain("not ready");
  });
});

describe("show_architecture", () => {
  it("normalises an absent graph reference and raises the workspace", async () => {
    const parsed = parsePresentationRequest({
      request_id: "architecture-1",
      action: { action: "show_architecture" },
    });
    expect(parsed?.action).toEqual({ action: "show_architecture", graph_id: null });
    const showArchitecture = vi.fn(async () => true);
    const outcome = await applyPresentationRequest(parsed!, surfaces({ showArchitecture }));
    expect(showArchitecture).toHaveBeenCalledWith(null);
    expect(outcome).toEqual({ shown: true });
  });

  it("does not claim an unknown graph appeared", async () => {
    const outcome = await applyPresentationRequest(
      {
        request_id: "architecture-2",
        action: { action: "show_architecture", graph_id: "missing" },
      },
      surfaces({ showArchitecture: vi.fn(() => false) }),
    );
    expect(outcome.shown).toBe(false);
    expect(outcome.reason).toContain("not available");
  });
});

describe("show_workspace", () => {
  it("raises only an installed workspace", async () => {
    const parsed = parsePresentationRequest({
      request_id: "workspace-1",
      action: { action: "show_workspace", workspace: "meridian" },
    });
    const showWorkspace = vi.fn(async () => true);
    const outcome = await applyPresentationRequest(parsed!, surfaces({ showWorkspace }));
    expect(showWorkspace).toHaveBeenCalledWith("meridian");
    expect(outcome).toEqual({ shown: true });
    for (const workspace of ["projects", "code_diff", "status"] as const) {
      expect(parsePresentationRequest({
        request_id: `workspace-${workspace}`,
        action: { action: "show_workspace", workspace },
      })?.action).toEqual({ action: "show_workspace", workspace });
    }
    expect(parsePresentationRequest({
      request_id: "workspace-2",
      action: { action: "show_workspace", workspace: "arbitrary-route" },
    })).toBeNull();
  });
});

describe("parsePresentationRequest", () => {
  it("reads each of the three view changes", () => {
    expect(
      parsePresentationRequest({ request_id: "a", action: { action: "show_map", place: "London" } }),
    ).not.toBeNull();
    expect(
      parsePresentationRequest({
        request_id: "b",
        action: { action: "show_chart", instrument: "sp500" },
      }),
    ).not.toBeNull();
    expect(
      parsePresentationRequest({
        request_id: "c",
        action: { action: "open_article", story_id: "s1", url: "https://example.com" },
      }),
    ).not.toBeNull();
  });

  it("reads explicit compact-widget state and the two camera modes", () => {
    expect(parsePresentationRequest({
      request_id: "w1",
      action: { action: "set_chat_widget", visible: true },
    })?.action).toEqual({ action: "set_chat_widget", visible: true });
    expect(parsePresentationRequest({
      request_id: "w2",
      action: { action: "set_music_widget", visible: false },
    })?.action).toEqual({ action: "set_music_widget", visible: false });
    expect(parsePresentationRequest({
      request_id: "c1",
      action: { action: "show_camera", mode: "gesture" },
    })?.action).toEqual({ action: "show_camera", mode: "gesture" });
    expect(parsePresentationRequest({
      request_id: "c2",
      action: { action: "show_camera", mode: "rear" },
    })).toBeNull();
  });

  it("refuses anything it cannot act on", () => {
    // Unparseable requests are left to the executor's own timeout: inventing a
    // verdict about a request we did not understand is worse than silence.
    for (const payload of [
      null,
      undefined,
      42,
      {},
      { request_id: "" , action: { action: "show_map", place: "x" } },
      { request_id: "a", action: { action: "show_map" } },
      { request_id: "a", action: { action: "teleport", place: "x" } },
      { request_id: "a", action: { action: "open_article", story_id: "s" } },
    ]) {
      expect(parsePresentationRequest(payload)).toBeNull();
    }
  });
});

describe("applyPresentationRequest", () => {
  it("sets widget state explicitly and confirms the camera only after startup", async () => {
    const surface = surfaces();
    expect(await applyPresentationRequest(
      { request_id: "w1", action: { action: "set_chat_widget", visible: true } },
      surface,
    )).toEqual({ shown: true });
    expect(surface.setChatWidget).toHaveBeenCalledWith(true);

    expect(await applyPresentationRequest(
      { request_id: "w2", action: { action: "set_music_widget", visible: false } },
      surface,
    )).toEqual({ shown: true });
    expect(surface.setMusicWidget).toHaveBeenCalledWith(false);

    expect(await applyPresentationRequest(
      { request_id: "c1", action: { action: "show_camera", mode: "desk" } },
      surface,
    )).toEqual({ shown: true });
    expect(surface.showCamera).toHaveBeenCalledWith("desk");
  });

  it("raises the map and confirms it", async () => {
    // The exact case the owner hit: she had a map and told him she could not
    // show him one, because nothing was answering the request.
    const surface = surfaces();
    const outcome = await applyPresentationRequest(
      { request_id: "a", action: { action: "show_map", place: "London" } },
      surface,
    );
    expect(surface.showMap).toHaveBeenCalledWith("London");
    expect(outcome).toEqual({ shown: true });
  });

  it("reports a place that did not resolve, with the reason", async () => {
    // Not a generic refusal: Eevee can say what actually went wrong.
    const outcome = await applyPresentationRequest(
      { request_id: "a", action: { action: "show_map", place: "Nowhereton" } },
      surfaces({ showMap: vi.fn(async () => false) }),
    );
    expect(outcome.shown).toBe(false);
    expect(outcome.reason).toContain("Nowhereton");
  });

  it("reports an instrument that is not tracked", async () => {
    const outcome = await applyPresentationRequest(
      { request_id: "a", action: { action: "show_chart", instrument: "btcusd" } },
      surfaces({ showChart: vi.fn(async () => false) }),
    );
    expect(outcome.shown).toBe(false);
    expect(outcome.reason).toContain("btcusd");
  });

  it("opens an article with the runtime's own URL", async () => {
    const surface = surfaces();
    await applyPresentationRequest(
      {
        request_id: "a",
        action: { action: "open_article", story_id: "s1", url: "https://example.com/a" },
      },
      surface,
    );
    expect(surface.openArticle).toHaveBeenCalledWith("s1", "https://example.com/a");
  });

  it("treats a thrown handler as a surface that did not appear", async () => {
    // Reporting "shown" here would be the lie the whole round trip exists to
    // prevent — the map engine failing to load is exactly this path.
    const outcome = await applyPresentationRequest(
      { request_id: "a", action: { action: "show_map", place: "London" } },
      surfaces({
        showMap: vi.fn(async () => {
          throw new Error("map engine failed to load");
        }),
      }),
    );
    expect(outcome.shown).toBe(false);
    expect(outcome.reason).toContain("map engine failed to load");
  });

  it("accepts a synchronous surface as well as an async one", async () => {
    const outcome = await applyPresentationRequest(
      { request_id: "a", action: { action: "show_map", place: "London" } },
      surfaces({ showMap: vi.fn(() => true) }),
    );
    expect(outcome).toEqual({ shown: true });
  });
});

describe("show_coverage", () => {
  it("carries a subject and never a destination", () => {
    // The point of the whole action. Eevee names WHAT to cover; the runtime
    // does the searching and holds every URL that comes back. A subject cannot
    // be a destination, so a headline cannot steer her into opening one.
    const parsed = parsePresentationRequest({
      request_id: "c1",
      action: { action: "show_coverage", subject: "the Los Angeles wildfires" },
    });
    expect(parsed?.action).toEqual({
      action: "show_coverage",
      subject: "the Los Angeles wildfires",
      angle: null,
    });
  });

  it("normalises a missing, null or empty angle to null", () => {
    // Three spellings of "just search the subject" reaching one value, so no
    // caller has to know which of them the runtime happened to send.
    for (const angle of [undefined, null, ""]) {
      const parsed = parsePresentationRequest({
        request_id: "c2",
        action: { action: "show_coverage", subject: "the strike", angle },
      });
      expect(parsed?.action).toMatchObject({ angle: null });
    }
  });

  it("keeps an angle that narrows the subject", () => {
    const parsed = parsePresentationRequest({
      request_id: "c3",
      action: {
        action: "show_coverage",
        subject: "the wildfire",
        angle: "the evacuation orders",
      },
    });
    expect(parsed?.action).toMatchObject({ angle: "the evacuation orders" });
  });

  it("raises the wall and reports it shown", async () => {
    const surface = surfaces();
    const outcome = await applyPresentationRequest(
      {
        request_id: "c4",
        action: { action: "show_coverage", subject: "the summit", angle: null },
      },
      surface,
    );
    expect(surface.showCoverage).toHaveBeenCalledWith("the summit", null);
    expect(outcome.shown).toBe(true);
  });

  it("says nothing resolved rather than claiming a wall appeared", async () => {
    // The honest-failure property this whole round trip exists for. A subject
    // with no place, no footage and no related coverage produces an apology
    // panel, and "shown: true" over an apology panel is the lie.
    const surface = surfaces({ showCoverage: vi.fn(async () => false) });
    const outcome = await applyPresentationRequest(
      {
        request_id: "c5",
        action: { action: "show_coverage", subject: "nothing at all", angle: null },
      },
      surface,
    );
    expect(outcome.shown).toBe(false);
    expect(outcome.reason).toContain("nothing at all");
  });

  it("is refused when it is not given a subject", () => {
    expect(
      parsePresentationRequest({
        request_id: "c6",
        action: { action: "show_coverage" },
      }),
    ).toBeNull();
  });
});
