/**
 * The half of the presentation bridge that actually puts something on screen.
 *
 * # The gap this closes
 *
 * `presentation_bridge.rs` was built to be honest: it emits a request, waits to
 * be told whether the surface appeared, and reports "shown" only on a positive
 * acknowledgement — because "returning 'shown' without having observed it would
 * be the same lie in a new place".
 *
 * Nothing was listening. The executor emitted into the void, waited out its
 * three-second deadline, and correctly reported that the window never
 * confirmed. Eevee then told the owner, reasonably and wrongly:
 *
 * > "I can't show the map in this view right now because that window action
 * > isn't available here. If you open a map app or site, I can help you pick a
 * > specific place in London to focus on."
 *
 * She could show him the map. She had a map. The acknowledgement channel simply
 * had one end.
 *
 * # Why the acknowledgement is not a formality
 *
 * It would be easy to reply "shown" the moment the event arrives. That would
 * restore exactly the dishonesty the Rust side was written to avoid: a map
 * engine that fails to load, a place that does not geocode, and an article with
 * no URL are all real, and all of them mean the surface did not appear. So each
 * handler reports what actually happened, and a failure travels back with its
 * reason so Eevee can say the true thing instead of a generic refusal.
 */

import { useEffect } from "react";

export const PRESENTATION_REQUEST_EVENT = "eevee://presentation-request";

export type PresentationWorkspace =
  | "projects"
  | "code_diff"
  | "research"
  | "meridian"
  | "rankforge"
  | "marketing"
  | "health"
  | "status";

/** The view changes, as `presentation_actions::PresentationAction` tags them. */
export type PresentationAction =
  | { action: "set_chat_widget"; visible: boolean }
  | { action: "set_music_widget"; visible: boolean }
  | { action: "show_camera"; mode: "desk" | "gesture" }
  | {
    action: "show_news";
    place: string | null;
    section: string | null;
    subject: string | null;
  }
  | { action: "show_route"; destination: string }
  | { action: "show_more_coverage" }
  | { action: "compose"; surface: unknown }
  | { action: "show_map"; place: string }
  | { action: "show_chart"; instrument: string }
  | { action: "open_article"; story_id: string; url: string }
  | { action: "show_coverage"; subject: string; angle: string | null }
  | { action: "show_media_wall"; channel: string | null }
  | { action: "show_schedule" }
  | { action: "show_project_status" }
  | { action: "show_architecture"; graph_id: string | null }
  | { action: "show_workspace"; workspace: PresentationWorkspace }
  | { action: "dismiss" };

export interface PresentationRequest {
  request_id: string;
  action: PresentationAction;
}

export interface PresentationSurfaces {
  /** Set explicit panel state; never toggle, so retries are idempotent. */
  setChatWidget(visible: boolean): Promise<boolean> | boolean;
  setMusicWidget(visible: boolean): Promise<boolean> | boolean;
  /** Raise the requested full-bleed camera composition. */
  showCamera(mode: "desk" | "gesture"): Promise<boolean> | boolean;
  /**
   * Raise the news rundown on Eevee's own screen.
   *
   * The action that was missing. Without it "pull up the news" had no tool
   * that could satisfy it, so the model reached for `application.open` and
   * launched Apple News — the only thing in its list that could put news in
   * front of him.
   */
  showNews(
    scope: { place: string | null; section: string | null; subject: string | null },
  ): Promise<boolean> | boolean;
  /** Draw the way to a destination on the map. */
  showRoute(destination: string): Promise<boolean> | boolean;
  /**
   * Page what is already up onto sources he has not seen.
   *
   * Resolves false when there is nothing further, which is a real answer:
   * showing him the same clips again and calling it more would be worse than
   * saying there is no more.
   */
  showMoreCoverage(): Promise<boolean> | boolean;
  /** Raise the map on a place. Resolve false when it could not be shown. */
  showMap(place: string): Promise<boolean> | boolean;
  /** Raise the chart for a tracked instrument. */
  showChart(instrument: string): Promise<boolean> | boolean;
  /** Open a story the runtime already resolved a URL for. */
  openArticle(storyId: string, url: string): Promise<boolean> | boolean;
  /**
   * Put a wall of coverage up about a subject Eevee named.
   *
   * The panels themselves — where it happened, clips of it, related articles —
   * are gathered here from sources this app fetches itself. Eevee supplies
   * only the words to look for, never a destination.
   *
   * Resolves false when nothing resolved, which is a real outcome and not an
   * error: a subject with no place, no footage and no related coverage should
   * make her say so rather than leave an empty wall on screen.
   */
  showCoverage(subject: string, angle: string | null): Promise<boolean> | boolean;
  /**
   * Raise the full-screen broadcast wall, tuned to a channel when named.
   *
   * These last four were reachable only by regex before — `App.tsx` matched
   * the owner's sentence and raised them without the model ever seeing it, so
   * a phrasing nobody had anticipated did nothing at all. They are hers now.
   */
  showMediaWall(channel: string | null): Promise<boolean> | boolean;
  /** His day, as a timeline. False when there is nothing scheduled to draw. */
  showSchedule(): Promise<boolean> | boolean;
  /** What the projects and running work are actually doing. */
  showProjectStatus(): Promise<boolean> | boolean;
  /** Raise the bidirectional architecture workspace, optionally for a known graph. */
  showArchitecture(graphId: string | null): Promise<boolean> | boolean;
  /** Raise one of the persistent bidirectional domain workspaces. */
  showWorkspace(
    workspace: PresentationWorkspace,
  ): Promise<boolean> | boolean;
  /**
   * Raise a view she composed out of primitives.
   *
   * The payload is `unknown` on purpose: `composedSurface.ts` owns reading it,
   * and typing it here would mean two places that have to agree about the wire
   * shape. False when nothing in it could be drawn.
   */
  compose(surface: unknown): Promise<boolean> | boolean;
  /** Put the current surface away and return to the hub. */
  dismiss(): Promise<boolean> | boolean;
}

/** Read an event payload, or `null` when it is not one we can act on. */
export function parsePresentationRequest(payload: unknown): PresentationRequest | null {
  if (typeof payload !== "object" || payload === null) return null;
  const record = payload as { request_id?: unknown; action?: unknown };
  if (typeof record.request_id !== "string" || record.request_id === "") return null;
  const action = record.action;
  if (typeof action !== "object" || action === null) return null;
  const kind = (action as { action?: unknown }).action;
  if (kind === "set_chat_widget" || kind === "set_music_widget") {
    const visible = (action as { visible?: unknown }).visible;
    if (typeof visible !== "boolean") return null;
    return {
      request_id: record.request_id,
      action: { action: kind, visible },
    };
  }
  if (kind === "show_camera") {
    const mode = (action as { mode?: unknown }).mode;
    if (mode !== "desk" && mode !== "gesture") return null;
    return {
      request_id: record.request_id,
      action: { action: "show_camera", mode },
    };
  }
  if (kind === "show_news") {
    // Absent, empty and null all mean "not scoped on this axis", normalised
    // here so no caller has to remember three spellings of the same thing.
    const part = (name: "place" | "section" | "subject"): string | null => {
      const value = (action as Record<string, unknown>)[name];
      return typeof value === "string" && value !== "" ? value : null;
    };
    return {
      request_id: record.request_id,
      action: {
        action: "show_news",
        place: part("place"),
        section: part("section"),
        subject: part("subject"),
      },
    };
  }
  if (
    kind === "show_route"
    && typeof (action as { destination?: unknown }).destination === "string"
  ) {
    return { request_id: record.request_id, action: action as PresentationAction };
  }
  if (kind === "show_map" && typeof (action as { place?: unknown }).place === "string") {
    return { request_id: record.request_id, action: action as PresentationAction };
  }
  if (kind === "show_chart" && typeof (action as { instrument?: unknown }).instrument === "string") {
    return { request_id: record.request_id, action: action as PresentationAction };
  }
  if (
    kind === "open_article"
    && typeof (action as { url?: unknown }).url === "string"
    && typeof (action as { story_id?: unknown }).story_id === "string"
  ) {
    return { request_id: record.request_id, action: action as PresentationAction };
  }
  if (
    kind === "show_schedule"
    || kind === "show_project_status"
    || kind === "show_more_coverage"
    || kind === "dismiss"
  ) {
    return { request_id: record.request_id, action: { action: kind } };
  }
  if (kind === "show_architecture") {
    const graphId = (action as { graph_id?: unknown }).graph_id;
    if (graphId !== undefined && graphId !== null && typeof graphId !== "string") return null;
    return {
      request_id: record.request_id,
      action: {
        action: "show_architecture",
        graph_id: typeof graphId === "string" && graphId !== "" ? graphId : null,
      },
    };
  }
  if (kind === "show_workspace") {
    const workspace = (action as { workspace?: unknown }).workspace;
    if (
      workspace !== "projects"
      && workspace !== "code_diff"
      && workspace !== "research"
      && workspace !== "meridian"
      && workspace !== "rankforge"
      && workspace !== "marketing"
      && workspace !== "health"
      && workspace !== "status"
    ) return null;
    return {
      request_id: record.request_id,
      action: { action: "show_workspace", workspace },
    };
  }
  if (kind === "compose" && typeof (action as { surface?: unknown }).surface === "object") {
    return {
      request_id: record.request_id,
      action: { action: "compose", surface: (action as { surface: unknown }).surface },
    };
  }
  if (kind === "show_media_wall") {
    const channel = (action as { channel?: unknown }).channel;
    return {
      request_id: record.request_id,
      action: {
        action: "show_media_wall",
        // Absent and null both mean "the wall itself, leave the tuning alone".
        channel: typeof channel === "string" && channel !== "" ? channel : null,
      },
    };
  }
  if (kind === "show_coverage" && typeof (action as { subject?: unknown }).subject === "string") {
    const angle = (action as { angle?: unknown }).angle;
    return {
      request_id: record.request_id,
      action: {
        action: "show_coverage",
        subject: (action as { subject: string }).subject,
        // Absent and null mean the same thing — search the subject itself —
        // so both normalise here rather than at every use.
        angle: typeof angle === "string" && angle !== "" ? angle : null,
      },
    };
  }
  return null;
}

/**
 * Carry out one request and say honestly whether it worked.
 *
 * Exported so the decision can be tested without Tauri or a window.
 */
export async function applyPresentationRequest(
  request: PresentationRequest,
  surfaces: PresentationSurfaces,
): Promise<{ shown: boolean; reason?: string }> {
  try {
    const { action } = request;
    if (action.action === "set_chat_widget") {
      const shown = await surfaces.setChatWidget(action.visible);
      return shown
        ? { shown: true }
        : { shown: false, reason: "The chat widget did not reach the requested state." };
    }
    if (action.action === "set_music_widget") {
      const shown = await surfaces.setMusicWidget(action.visible);
      return shown
        ? { shown: true }
        : { shown: false, reason: "The music widget did not reach the requested state." };
    }
    if (action.action === "show_camera") {
      const shown = await surfaces.showCamera(action.mode);
      return shown
        ? { shown: true }
        : { shown: false, reason: `The ${action.mode} camera could not start.` };
    }
    if (action.action === "show_news") {
      const shown = await surfaces.showNews({
        place: action.place,
        section: action.section,
        subject: action.subject,
      });
      return shown ? { shown: true } : { shown: false, reason: "The rundown is not ready yet." };
    }
    if (action.action === "show_route") {
      const shown = await surfaces.showRoute(action.destination);
      return shown
        ? { shown: true }
        : { shown: false, reason: `No route could be drawn to ${action.destination}.` };
    }
    if (action.action === "show_map") {
      const shown = await surfaces.showMap(action.place);
      return shown
        ? { shown: true }
        : { shown: false, reason: `The map could not resolve ${action.place}.` };
    }
    if (action.action === "show_chart") {
      const shown = await surfaces.showChart(action.instrument);
      return shown
        ? { shown: true }
        : { shown: false, reason: `${action.instrument} is not being tracked right now.` };
    }
    if (action.action === "show_coverage") {
      const shown = await surfaces.showCoverage(action.subject, action.angle);
      return shown
        ? { shown: true }
        : {
          shown: false,
          reason: `Nothing resolved for ${action.subject} — no place, no footage,`
            + " no related coverage.",
        };
    }
    if (action.action === "show_media_wall") {
      const shown = await surfaces.showMediaWall(action.channel);
      return shown
        ? { shown: true }
        : {
          shown: false,
          reason: action.channel === null
            ? "The broadcast wall could not come up."
            : `Nothing reachable is carrying ${action.channel}.`,
        };
    }
    if (action.action === "show_more_coverage") {
      const shown = await surfaces.showMoreCoverage();
      return shown
        ? { shown: true }
        : { shown: false, reason: "There is nothing further beyond what is already up." };
    }
    if (action.action === "compose") {
      const shown = await surfaces.compose(action.surface);
      return shown
        ? { shown: true }
        : { shown: false, reason: "None of those panels could be drawn." };
    }
    if (action.action === "show_schedule") {
      const shown = await surfaces.showSchedule();
      return shown
        ? { shown: true }
        : { shown: false, reason: "There is nothing scheduled to put up." };
    }
    if (action.action === "show_project_status") {
      const shown = await surfaces.showProjectStatus();
      return shown
        ? { shown: true }
        : { shown: false, reason: "There is no project state to show yet." };
    }
    if (action.action === "show_architecture") {
      const shown = await surfaces.showArchitecture(action.graph_id);
      return shown
        ? { shown: true }
        : { shown: false, reason: "That architecture graph is not available." };
    }
    if (action.action === "show_workspace") {
      const shown = await surfaces.showWorkspace(action.workspace);
      return shown
        ? { shown: true }
        : { shown: false, reason: `The ${action.workspace} workspace is not available.` };
    }
    if (action.action === "dismiss") {
      const shown = await surfaces.dismiss();
      return shown ? { shown: true } : { shown: false, reason: "Nothing was up to put away." };
    }
    const shown = await surfaces.openArticle(action.story_id, action.url);
    return shown ? { shown: true } : { shown: false, reason: "That article could not be opened." };
  } catch (error) {
    // A thrown handler is a surface that did not appear. Reporting it as shown
    // would be the lie the whole round trip exists to prevent.
    return { shown: false, reason: error instanceof Error ? error.message : String(error) };
  }
}

export interface PresentationRequestOptions {
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  listen: <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;
  surfaces: PresentationSurfaces;
}

/** Listen for requests from the runtime and answer them. */
export function usePresentationRequests(options: PresentationRequestOptions | null) {
  useEffect(() => {
    if (!options) return;
    const { invoke, listen, surfaces } = options;
    let disposed = false;
    let stop: (() => void) | undefined;
    void listen<unknown>(PRESENTATION_REQUEST_EVENT, (event) => {
      if (disposed) return;
      const request = parsePresentationRequest(event.payload);
      // An unparseable request is not acknowledged at all: the executor's own
      // timeout is the right outcome, and inventing a verdict about a request
      // we did not understand would be worse than saying nothing.
      if (request === null) return;
      void applyPresentationRequest(request, surfaces).then((outcome) =>
        invoke("acknowledge_presentation", {
          requestId: request.request_id,
          shown: outcome.shown,
          reason: outcome.reason ?? null,
        }).catch(() => undefined),
      );
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else stop = unlisten;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      stop?.();
    };
  }, [options]);
}
