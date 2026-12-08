export type DeskCameraPhase =
  | "idle"
  | "preparing"
  | "clearing"
  | "preRevealGap"
  | "revealing"
  | "active"
  | "concealing"
  | "returnGap"
  | "reassembling";

/** Durations measured from the desk-camera Reel, in milliseconds. */
export const DESK_CAMERA_TIMING = Object.freeze({
  clearing: 420,
  preRevealGap: 500,
  revealing: 760,
  concealing: 420,
  returnGap: 200,
  reassembling: 820,
});

/** The feed is interactive only after its reveal has begun and before exit. */
export function deskCameraFeedIsVisible(phase: DeskCameraPhase): boolean {
  return phase === "revealing" || phase === "active";
}

/** Eevee remains absent until the post-camera reassembly begins. */
export function deskCameraOrbPhase(
  phase: DeskCameraPhase,
): "hidden" | "reassembling" | "steady" {
  if (phase === "idle" || phase === "preparing") return "steady";
  if (phase === "reassembling") return "reassembling";
  return "hidden";
}

/** Entry can be cancelled cleanly; exit phases instead retarget their return. */
export function deskCameraPhaseOwnsNavigation(phase: DeskCameraPhase): boolean {
  return phase === "revealing"
    || phase === "active"
    || phase === "concealing"
    || phase === "returnGap";
}
