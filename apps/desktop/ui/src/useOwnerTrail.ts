import { useCallback, useEffect, useState } from "react";
import { EMPTY_TRAIL, type Trail } from "./trailModel";

/**
 * Read the trail from the append-only logs, on an interval while it is mounted.
 *
 * Deliberately not part of the runtime snapshot. The snapshot is the running
 * process describing itself; the trail has to be able to *contradict* the
 * running process or it is not evidence — it is Eevee's own account of herself
 * in a nicer font. Reading the database directly is the whole difference.
 */

/** Slow on purpose. This is a record, not a live feed. */
export const TRAIL_REFRESH_MS = 15_000;
export const TRAIL_PAGE = 30;

export interface OwnerTrail {
  readonly trail: Trail;
  readonly failure: string | null;
  readonly routine: boolean;
  readonly toggleRoutine: () => void;
}

export function useOwnerTrail(
  read: (includeRoutine: boolean) => Promise<Trail> = defaultRead,
): OwnerTrail {
  const [trail, setTrail] = useState<Trail>(EMPTY_TRAIL);
  const [failure, setFailure] = useState<string | null>(null);
  const [routine, setRoutine] = useState(false);

  useEffect(() => {
    // `disposed` rather than a bare async call: a read in flight when the panel
    // closes must not write to state afterwards, and on a database that is busy
    // the read outliving the mount is the ordinary case rather than the rare
    // one.
    let disposed = false;

    const refresh = async () => {
      try {
        const next = await read(routine);
        if (disposed) return;
        setTrail(next);
        setFailure(null);
      } catch (error) {
        if (disposed) return;
        // The previous page stays on screen behind the message. Blanking the
        // list on a transient read failure would make a locked database look
        // like an afternoon in which Eevee did nothing.
        setFailure(error instanceof Error ? error.message : String(error));
      }
    };

    void refresh();
    const timer = setInterval(() => void refresh(), TRAIL_REFRESH_MS);
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, [read, routine]);

  return {
    trail,
    failure,
    routine,
    toggleRoutine: useCallback(() => setRoutine((value) => !value), []),
  };
}

/**
 * The real read, through the Tauri global rather than an npm import — the same
 * bridge every other hook here uses, and the reason none of them need the
 * desktop shell to be under test.
 *
 * Outside the shell the bridge is absent, and an empty trail is the honest
 * answer: there is no database to have read.
 */
function defaultRead(includeRoutine: boolean): Promise<Trail> {
  if (typeof window === "undefined" || !window.__TAURI__) {
    return Promise.resolve(EMPTY_TRAIL);
  }
  return window.__TAURI__.core.invoke<Trail>(TRAIL_COMMAND, {
    includeRoutine,
    limit: TRAIL_PAGE,
  });
}

export const TRAIL_COMMAND = "owner_trail";
