import { useEffect, useRef, useState } from "react";
import type { AmbientHudSnapshot } from "./ambientHud";
import { AMBIENT_HUD_EVENT, AMBIENT_HUD_SNAPSHOT_COMMAND } from "./ambientHud";
import {
  retainListenerUnlessDisposed,
  shouldApplySnapshotRevision,
} from "./useEeveeRuntime";

/**
 * Subscribes to the ambient HUD provider. Outside the Tauri shell the value
 * stays null — an honest offline reading, never a fabricated one — except in
 * DEV, where `window.__EEVEE_DEV__.setAmbientSnapshot` can drive the HUD
 * from a fixture for visual review.
 */
export function useAmbientHud(): { ambient: AmbientHudSnapshot | null } {
  const [ambient, setAmbient] = useState<AmbientHudSnapshot | null>(null);
  const appliedRevision = useRef(-1);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const apply = (next: AmbientHudSnapshot) => {
      if (!shouldApplySnapshotRevision(appliedRevision.current, next.revision)) {
        return;
      }
      appliedRevision.current = next.revision;
      setAmbient(next);
    };

    const start = async () => {
      if (typeof window === "undefined" || !window.__TAURI__) return;
      try {
        const first = await window.__TAURI__.core.invoke<AmbientHudSnapshot>(
          AMBIENT_HUD_SNAPSHOT_COMMAND,
        );
        if (!disposed) apply(first);
      } catch {
        // Provider not ready yet is an expected offline state; the HUD keeps
        // rendering absent sections and the event stream can still recover.
      }
      if (disposed) return;
      unlisten = await retainListenerUnlessDisposed(
        window.__TAURI__.event.listen<AmbientHudSnapshot>(
          AMBIENT_HUD_EVENT,
          (event) => {
            if (disposed) return;
            apply(event.payload);
          },
        ),
        () => disposed,
      );
    };

    void start();
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!import.meta.env.DEV || typeof window === "undefined") return;
    const setAmbientSnapshot = (snapshot: unknown) => {
      // Wholesale replacement on purpose: the fixture flow needs to rewind or
      // clear the HUD, so the revision gate does not apply here.
      setAmbient(snapshot as AmbientHudSnapshot | null);
    };
    // Merge into the shared harness object in place so this registration
    // survives regardless of which owner registered first, and never clobbers
    // the other keys.
    const harness = (window.__EEVEE_DEV__
      ?? {}) as NonNullable<Window["__EEVEE_DEV__"]>;
    harness.setAmbientSnapshot = setAmbientSnapshot;
    window.__EEVEE_DEV__ = harness;
    return () => {
      if (window.__EEVEE_DEV__?.setAmbientSnapshot === setAmbientSnapshot) {
        delete window.__EEVEE_DEV__.setAmbientSnapshot;
      }
    };
  }, []);

  return { ambient };
}
