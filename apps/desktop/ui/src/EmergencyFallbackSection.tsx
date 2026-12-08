import { useState } from "react";

export interface ManualEmergencyFallback {
  available: boolean;
  title: string;
  primary_instruction: string;
  location_note: string;
  user_initiated_call_required: boolean;
  automated_contact_performed: boolean;
}

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

export interface EmergencyFallbackSectionProps {
  invoke?: Invoke;
  initialFallback?: ManualEmergencyFallback | null;
}

function defaultInvoke<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const bridge = window.__TAURI__?.core;
  if (!bridge) {
    return Promise.reject(new Error("Desktop bridge unavailable"));
  }
  return bridge.invoke<T>(command, args);
}

/**
 * A deliberately manual emergency path.
 *
 * It never renders a dial link and never calls an external transport. Opening
 * it only retrieves locally bundled instructions; the owner must use a phone.
 */
export function EmergencyFallbackSection({
  invoke = defaultInvoke,
  initialFallback = null,
}: EmergencyFallbackSectionProps) {
  const [fallback, setFallback] = useState(initialFallback);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const open = async () => {
    setLoading(true);
    setError(null);
    try {
      const value = await invoke<ManualEmergencyFallback>(
        "emergency_manual_fallback",
      );
      if (!value.available || value.automated_contact_performed) {
        throw new Error("Manual fallback failed its safety contract");
      }
      setFallback(value);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoading(false);
    }
  };

  return (
    <section className="drawer-section" aria-label="Emergency readiness">
      <header className="drawer-section-heading">
        <span>Emergency readiness</span>
        <small>Manual fallback</small>
      </header>
      <p className="system-detail">
        Automated emergency contact is disabled. A user-operated fallback is
        available without placing a call.
      </p>
      <div className="drawer-control-row emergency-fallback-controls">
        <button
          type="button"
          className="drawer-control"
          onClick={() => void open()}
          disabled={loading}
        >
          <strong>{loading ? "Opening…" : "Open emergency instructions"}</strong>
        </button>
      </div>
      {error && <p className="emergency-fallback-error">{error}</p>}

      {fallback && (
        <div
          className="emergency-fallback-overlay"
          role="dialog"
          aria-modal="true"
          aria-labelledby="emergency-fallback-title"
        >
          <div className="emergency-fallback-card">
            <small>E.E.V.E. / MANUAL ONLY</small>
            <h2 id="emergency-fallback-title">{fallback.title}</h2>
            <p>{fallback.primary_instruction}</p>
            <p>{fallback.location_note}</p>
            <p className="emergency-fallback-safety">
              No call or message has been placed. You must initiate the call.
            </p>
            <button
              type="button"
              className="drawer-control"
              onClick={() => setFallback(null)}
            >
              <strong>Close</strong>
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
