import { useEffect, useMemo, useState } from "react";
import {
  activeScheduledJobs,
  failedScheduledJobs,
  orderedSchedules,
  schedulingWireLabel,
  visibleNotifications,
} from "./schedulingModel";
import type { SchedulingView } from "./schedulingModel";
import type { MissionControlSnapshot } from "./types";
import type { AmbientConsentStatus } from "./ambientConsent";
import type { AmbientListeningSnapshot } from "./ambientListening";
import BusinessLoginSection from "./BusinessLoginSection";
import "./controlsSurface.css";

export interface SafetyControlSnapshot {
  machine_access_enabled: boolean;
  machine_access_reason: string;
  all_work_paused: boolean;
  emergency_shutdown_requested: boolean;
}

/*
 * The control room — the dock's settings tab.
 *
 * This is where the owner reads the switches that govern her: the night law,
 * how she starts work on her own, what the scheduler is holding, and whether
 * the runtime underneath is actually alive. Almost everything here is a FACT,
 * not a control, and that is the design: the standing rules are changed by
 * asking her in conversation, and a switch that does nothing is a lie this
 * room refuses to tell. The one real control is tonight's voice switch, and
 * it only exists while the night watch is on.
 */

export interface ControlsSurfaceProps {
  snapshot: MissionControlSnapshot | null;
  /** True while the quiet window (00:00–08:00) is live. */
  nightActive: boolean;
  /** Whether her reply voice is withheld tonight. */
  nightVoiceMuted: boolean;
  /** Flips tonight's voice override; scoped to this night only. */
  onFlipNightVoice: () => void;
  ambientConsentAvailable: boolean;
  ambientConsent: AmbientConsentStatus | null;
  ambientConsentBusy: boolean;
  ambientConsentError: string | null;
  ambientListeningAvailable: boolean;
  ambientListening: AmbientListeningSnapshot;
  onBeginAmbientConsent: (durationMs: number) => void;
  onWithdrawAmbientConsent: () => void;
  onStartAmbientListening: () => void;
  onStopAmbientListening: () => void;
  safety: SafetyControlSnapshot | null;
  onPauseAllWork: () => Promise<void>;
  onSetMachineAccess: (enabled: boolean) => Promise<void>;
  onEmergencyShutdown: () => Promise<void>;
  onClearEmergencyShutdown: () => Promise<void>;
  onRevokeAuthorization: (authorizationId: string) => Promise<void>;
  scheduling: SchedulingView;
  entering: boolean;
  nowUnixMs: number;
  formatClock: (unixMs: number) => string;
  onExit: () => void;
}

export default function ControlsSurface({
  snapshot,
  nightActive,
  nightVoiceMuted,
  onFlipNightVoice,
  ambientConsentAvailable,
  ambientConsent,
  ambientConsentBusy,
  ambientConsentError,
  ambientListeningAvailable,
  ambientListening,
  onBeginAmbientConsent,
  onWithdrawAmbientConsent,
  onStartAmbientListening,
  onStopAmbientListening,
  safety,
  onPauseAllWork,
  onSetMachineAccess,
  onEmergencyShutdown,
  onClearEmergencyShutdown,
  onRevokeAuthorization,
  scheduling,
  entering,
  nowUnixMs,
  formatClock,
  onExit,
}: ControlsSurfaceProps) {
  const schedules = useMemo(
    () => orderedSchedules(scheduling.schedules),
    [scheduling.schedules],
  );
  const activeJobs = useMemo(
    () => activeScheduledJobs(scheduling.jobs),
    [scheduling.jobs],
  );
  const failedJobs = useMemo(
    () => failedScheduledJobs(scheduling.jobs),
    [scheduling.jobs],
  );
  const notifications = useMemo(
    () => visibleNotifications(scheduling.notifications),
    [scheduling.notifications],
  );
  const [ownerConfirmed, setOwnerConfirmed] = useState(false);
  const [otherPeopleConfirmed, setOtherPeopleConfirmed] = useState(false);
  const [consentDurationMs, setConsentDurationMs] = useState(60 * 60_000);
  const [safetyBusy, setSafetyBusy] = useState<string | null>(null);
  const [safetyError, setSafetyError] = useState<string | null>(null);
  const consentActive = Boolean(
    ambientConsent?.active
      && ambientConsent.expiresAtUnixMs !== null
      && ambientConsent.expiresAtUnixMs > nowUnixMs,
  );
  const activeConsentExpiry = consentActive
    ? (ambientConsent?.expiresAtUnixMs ?? null)
    : null;
  const listeningActive = ambientListening.phase === "listening";
  const listeningBusy = ambientListening.phase === "starting";
  const activeAuthorizations = (snapshot?.authorizations ?? []).filter(
    (authorization) => !authorization.revoked,
  );

  const runSafetyAction = (id: string, action: () => Promise<void>) => {
    if (safetyBusy) return;
    setSafetyBusy(id);
    setSafetyError(null);
    void action()
      .catch((error) => {
        setSafetyError(error instanceof Error ? error.message : String(error));
      })
      .finally(() => setSafetyBusy(null));
  };

  // Escape leaves, for the same reason the audio tab binds it: the dock is
  // chrome other rules can hide, and a full-bleed room must never trap him.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onExit();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onExit]);

  const supervisor = scheduling.supervisor;
  const approvals = snapshot ? snapshot.pending_approvals.length : null;

  const clock = (unixMs: number | null | undefined, absent: string): string =>
    unixMs === null || unixMs === undefined ? absent : formatClock(unixMs);

  // The house reading of these free-form statuses (sentinelModel does the
  // same): "ready" is the one healthy word the runtime sends; anything else
  // is attention, never silently normal.
  const statusTone = (status: string): string =>
    status.trim().toLowerCase() === "ready" ? "is-ok" : "is-warn";

  return (
    <section
      className={`controls-surface${entering ? " is-entering" : ""}`}
      aria-label="Controls"
    >
      <div className="controls-grid" aria-hidden="true" />

      <header className="controls-masthead">
        <p className="controls-eyebrow">CONTROLS // THE STANDING LAW</p>
        <span className="controls-clock">{formatClock(nowUnixMs)}</span>
      </header>

      <div className="controls-column">
        <section className="controls-panel" aria-label="Night and quiet">
          <header className="controls-heading">
            <span>Night &amp; Quiet</span>
            <span
              className={`controls-phase${nightActive ? " is-night" : ""}`}
              role="status"
            >
              {nightActive ? "silent" : "off"}
            </span>
          </header>
          <p className="controls-law">
            {"Silent 00:00–08:00, and until you open the app; findings queue for morning. Life-safety alarms are the only exception."}
          </p>
          {nightActive && (
            <div className="controls-night-row">
              <button
                type="button"
                className={`controls-night-switch${nightVoiceMuted ? "" : " is-live"}`}
                onClick={onFlipNightVoice}
              >
                [night:{nightVoiceMuted ? "text-only" : "voice on"}]
              </button>
              <span className="controls-scope">
                {"this night only — tomorrow starts muted again"}
              </span>
            </div>
          )}
          <p className="controls-ask">
            The quiet window itself has no dial here. To move it, ask her.
          </p>
        </section>

        <section className="controls-panel" aria-label="Room context consent">
          <header className="controls-heading">
            <span>Room Context</span>
            <span
              className={`controls-phase${consentActive ? " is-consented" : ""}`}
              role="status"
            >
              {!ambientConsentAvailable
                ? "unavailable"
                : ambientConsent === null
                  ? "checking"
                  : consentActive
                    ? listeningActive
                      ? "listening"
                      : "consented"
                    : "off"}
            </span>
          </header>

          {activeConsentExpiry !== null ? (
            <>
              <p className="controls-law">
                Consented room context is active until {formatClock(activeConsentExpiry)}.
              </p>
              <p className="controls-fact">
                Other people’s live-room words may remain in the short local
                context buffer so E.E.V.E. can follow the conversation when invited.
              </p>
              <p className="controls-fact">
                {listeningActive
                  ? "The local microphone is observing. Silence remains the default until you address E.E.V.E. or an interruption is justified."
                  : listeningBusy
                    ? "The local microphone is starting…"
                    : "Consent is active, but the microphone remains off until you start listening separately."}
              </p>
              <div className="controls-consent-actions">
                {listeningActive || listeningBusy ? (
                  <button
                    type="button"
                    className="controls-consent-stop"
                    disabled={listeningBusy}
                    onClick={onStopAmbientListening}
                  >
                    {listeningBusy ? "Starting…" : "Stop local listening"}
                  </button>
                ) : (
                  <button
                    type="button"
                    className="controls-consent-start"
                    disabled={!ambientListeningAvailable || ambientConsentBusy}
                    onClick={onStartAmbientListening}
                  >
                    {ambientListening.phase === "error" ? "Try local listening again" : "Start local listening"}
                  </button>
                )}
                <button
                  type="button"
                  className="controls-consent-stop"
                  disabled={ambientConsentBusy}
                  onClick={onWithdrawAmbientConsent}
                >
                  {ambientConsentBusy
                    ? "Stopping…"
                    : "Stop and discard other-person context"}
                </button>
              </div>
            </>
          ) : ambientConsentAvailable && ambientConsent !== null ? (
            <>
              <p className="controls-fact">
                With everyone’s agreement, E.E.V.E. may keep their live-room
                words in a short local buffer so she can follow the conversation
                when invited.
              </p>
              <div className="controls-consent-checks">
                <label className="controls-consent-check">
                  <input
                    type="checkbox"
                    checked={ownerConfirmed}
                    onChange={(event) => setOwnerConfirmed(event.target.checked)}
                  />
                  <span>I’m Connor, and I’m starting this session.</span>
                </label>
                <label className="controls-consent-check">
                  <input
                    type="checkbox"
                    checked={otherPeopleConfirmed}
                    onChange={(event) =>
                      setOtherPeopleConfirmed(event.target.checked)}
                  />
                  <span>Everyone else present has agreed to room context.</span>
                </label>
              </div>
              <div className="controls-consent-actions">
                <label className="controls-consent-duration">
                  <span>Keep context for</span>
                  <select
                    value={consentDurationMs}
                    onChange={(event) =>
                      setConsentDurationMs(Number(event.target.value))}
                  >
                    <option value={30 * 60_000}>30 minutes</option>
                    <option value={60 * 60_000}>1 hour</option>
                    <option value={2 * 60 * 60_000}>2 hours</option>
                  </select>
                </label>
                <button
                  type="button"
                  className="controls-consent-start"
                  disabled={
                    ambientConsentBusy
                    || !ownerConfirmed
                    || !otherPeopleConfirmed
                  }
                  onClick={() => {
                    setOwnerConfirmed(false);
                    setOtherPeopleConfirmed(false);
                    onBeginAmbientConsent(consentDurationMs);
                  }}
                >
                  {ambientConsentBusy ? "Starting…" : "Start room context"}
                </button>
              </div>
            </>
          ) : (
            <p className="controls-empty">
              {ambientConsentAvailable
                ? "Checking the desktop runtime…"
                : "The desktop runtime is unavailable. No room-context session can start."}
            </p>
          )}
          <p className="controls-ask">
            This permission does not turn on the microphone and never gives
            E.E.V.E. permission to answer. Listening remains a separate control.
          </p>
          {ambientConsentError && (
            <p className="controls-alert" role="alert">
              {ambientConsentError}
            </p>
          )}
          {ambientListening.error && (
            <p className="controls-alert" role="alert">
              {ambientListening.error}
            </p>
          )}
        </section>

        <section className="controls-panel" aria-label="Autonomy">
          <header className="controls-heading">
            <span>Autonomy</span>
            {approvals === null ? (
              <span className="controls-count">waiting on you: unreported</span>
            ) : (
              <span
                className={`controls-count${approvals > 0 ? " is-warn" : ""}`}
                role="status"
              >
                waiting on you: {approvals}
              </span>
            )}
          </header>
          <p className="controls-fact">
            {"She starts work from observations: broken tests, failed jobs, open questions, standing goals, and the approved day plan."}
          </p>
          <p className="controls-fact">
            Two agent slots always stay reserved for your own asks.
          </p>
          <p className="controls-ask">
            Her scope is set in conversation, not here. To widen or narrow
            what she may start on her own, ask her.
          </p>
        </section>

        <section className="controls-panel" aria-label="Hard safety controls">
          <header className="controls-heading">
            <span>Hard Safety Controls</span>
            <span
              className={`controls-phase${safety?.emergency_shutdown_requested ? " is-night" : ""}`}
              role="status"
            >
              {safety === null
                ? "checking"
                : safety.emergency_shutdown_requested
                  ? "shutdown"
                  : "ready"}
            </span>
          </header>
          <p className="controls-law">
            These switches update Core immediately. They do not wait for an agent or a conversation turn.
          </p>
          <div className="controls-consent-actions">
            <button
              type="button"
              className="controls-consent-stop"
              disabled={Boolean(safetyBusy) || safety?.all_work_paused === true}
              onClick={() => runSafetyAction("pause-all", onPauseAllWork)}
            >
              {safetyBusy === "pause-all" ? "Pausing…" : "Pause all work"}
            </button>
            <button
              type="button"
              className="controls-consent-stop"
              disabled={Boolean(safetyBusy) || safety?.machine_access_enabled === false}
              onClick={() => runSafetyAction("machine-off", () => onSetMachineAccess(false))}
            >
              {safetyBusy === "machine-off" ? "Stopping…" : "Stop computer control"}
            </button>
            <button
              type="button"
              className="controls-consent-start"
              disabled={
                Boolean(safetyBusy)
                || safety === null
                || safety.machine_access_enabled
                || safety.emergency_shutdown_requested
              }
              onClick={() => runSafetyAction("machine-on", () => onSetMachineAccess(true))}
            >
              {safetyBusy === "machine-on" ? "Restoring…" : "Restore computer control"}
            </button>
          </div>
          <p className="controls-fact">
            Computer control and screen perception: {safety?.machine_access_enabled ? "on" : "off"}.
          </p>
          {activeAuthorizations.length > 0 && (
            <>
              <h4 className="controls-label">Active access envelopes</h4>
              <ul className="controls-list">
                {activeAuthorizations.map((authorization) => (
                  <li className="controls-row" key={authorization.authorization_id}>
                    <span className="controls-row-title">
                      {authorization.project_id ?? authorization.goal_id}
                    </span>
                    <span className="controls-row-meta">
                      {authorization.tool_ids.join(", ")}
                    </span>
                    <button
                      type="button"
                      className="controls-consent-stop"
                      disabled={Boolean(safetyBusy)}
                      onClick={() => runSafetyAction(
                        `revoke:${authorization.authorization_id}`,
                        () => onRevokeAuthorization(authorization.authorization_id),
                      )}
                    >
                      Revoke access
                    </button>
                  </li>
                ))}
              </ul>
            </>
          )}
          <div className="controls-consent-actions">
            {safety?.emergency_shutdown_requested ? (
              <button
                type="button"
                className="controls-consent-start"
                disabled={Boolean(safetyBusy)}
                onClick={() => runSafetyAction("clear-shutdown", onClearEmergencyShutdown)}
              >
                {safetyBusy === "clear-shutdown" ? "Clearing…" : "Clear emergency shutdown"}
              </button>
            ) : (
              <button
                type="button"
                className="controls-consent-stop"
                disabled={Boolean(safetyBusy) || safety === null}
                onClick={() => runSafetyAction("emergency", onEmergencyShutdown)}
              >
                {safetyBusy === "emergency" ? "Shutting down…" : "Emergency shutdown"}
              </button>
            )}
          </div>
          {safetyError && <p className="controls-alert" role="alert">{safetyError}</p>}
        </section>

        <section className="controls-panel" aria-label="Scheduler">
          <header className="controls-heading">
            <span>Scheduler</span>
            <span
              className={`controls-count is-${supervisor.status}`}
              role="status"
            >
              {schedulingWireLabel(supervisor.status)}
            </span>
          </header>
          <p className="controls-fact">
            Supervisor {schedulingWireLabel(supervisor.status).toLowerCase()}
            {" · next wake "}
            {clock(supervisor.next_wake_at_unix_ms, "none planned")}
            {" · "}
            {supervisor.enabled_schedules} enabled · {supervisor.queued_jobs}{" "}
            queued · {supervisor.awaiting_approval_jobs} awaiting approval ·{" "}
            {supervisor.blocked_jobs} blocked
          </p>
          {supervisor.degraded && (
            <p className="controls-alert" role="alert">
              Scheduler supervision is degraded. No healthy status is claimed.
            </p>
          )}

          <h4 className="controls-label">Schedules</h4>
          {schedules.length === 0 ? (
            <p className="controls-empty">No schedules are configured.</p>
          ) : (
            <ul className="controls-list">
              {schedules.map((schedule) => (
                <li className="controls-row" key={schedule.schedule_id}>
                  <span className="controls-row-title">{schedule.title}</span>
                  <span className="controls-row-meta">
                    {schedule.cancelled
                      ? "cancelled"
                      : schedule.enabled
                        ? "enabled"
                        : "disabled"}
                    {" · next "}
                    {clock(schedule.next_run_unix_ms, "not scheduled")}
                    {" · "}
                    {schedulingWireLabel(schedule.consequence)}
                    {" · "}
                    {schedule.requires_approval
                      ? "approval per run"
                      : "no approval"}
                  </span>
                </li>
              ))}
            </ul>
          )}

          <h4 className="controls-label">Active jobs</h4>
          {activeJobs.length === 0 ? (
            <p className="controls-empty">No active jobs.</p>
          ) : (
            <ul className="controls-list">
              {activeJobs.map((job) => (
                <li className="controls-row" key={job.job_id}>
                  <span className="controls-row-title">{job.tool_id}</span>
                  <span className="controls-row-meta">
                    {schedulingWireLabel(job.status)}
                    {" · for "}
                    {formatClock(job.scheduled_for_unix_ms)}
                    {" · attempt "}
                    {job.attempt_count}
                  </span>
                </li>
              ))}
            </ul>
          )}

          <h4 className="controls-label">Failed jobs</h4>
          {failedJobs.length === 0 ? (
            <p className="controls-empty">No failed jobs.</p>
          ) : (
            <ul className="controls-list">
              {failedJobs.map((job) => (
                <li className="controls-row is-fault" key={job.job_id}>
                  <span className="controls-row-title">{job.tool_id}</span>
                  <span className="controls-row-meta">
                    {schedulingWireLabel(job.status)}
                    {job.blocker_code ? ` · ${job.blocker_code}` : ""}
                    {" · "}
                    {formatClock(job.updated_at_unix_ms)}
                  </span>
                </li>
              ))}
            </ul>
          )}

          <h4 className="controls-label">Notifications</h4>
          {notifications.length === 0 ? (
            <p className="controls-empty">No scheduler notifications.</p>
          ) : (
            <ul className="controls-list">
              {notifications.map((notification) => (
                <li
                  className={`controls-row${notification.acknowledged ? "" : " is-unread"}`}
                  key={notification.notification_id}
                >
                  <span className="controls-row-title">
                    {schedulingWireLabel(notification.kind)}
                  </span>
                  <span className="controls-row-meta">
                    {formatClock(notification.created_at_unix_ms)}
                    {" · "}
                    {notification.acknowledged
                      ? "acknowledged"
                      : "unacknowledged"}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </section>

        <BusinessLoginSection />

        <section className="controls-panel" aria-label="Runtime health">
          <header className="controls-heading">
            <span>Runtime Health</span>
            {snapshot && (
              <span className="controls-count">
                rev {snapshot.snapshot_revision}
              </span>
            )}
          </header>
          {snapshot === null ? (
            <p className="controls-empty">
              {"The runtime hasn’t reported yet."}
            </p>
          ) : (
            <>
              <ul className="controls-chips">
                <li
                  className={`controls-chip ${statusTone(snapshot.runtime_status)}`}
                >
                  <span className="controls-chip-name">runtime</span>
                  <span className="controls-chip-state">
                    {snapshot.runtime_status}
                  </span>
                </li>
                <li
                  className={`controls-chip ${statusTone(snapshot.kernel_status)}`}
                >
                  <span className="controls-chip-name">kernel</span>
                  <span className="controls-chip-state">
                    {snapshot.kernel_status}
                  </span>
                </li>
                <li
                  className={`controls-chip ${statusTone(snapshot.event_system_status)}`}
                >
                  <span className="controls-chip-name">events</span>
                  <span className="controls-chip-state">
                    {snapshot.event_system_status}
                  </span>
                </li>
              </ul>
              <p className="controls-fact">
                {snapshot.tools.length} tools registered ·{" "}
                {snapshot.event_count} events seen
              </p>
              <p className="controls-ask">
                latest: {snapshot.latest_event_summary}
              </p>
            </>
          )}
        </section>
      </div>

      <div className="controls-tags">
        <button type="button" className="controls-exit" onClick={onExit}>
          [ &gt; exit ]
        </button>
        <span>[ controls ]</span>
        <span>[ {nightActive ? "night watch" : "day"} ]</span>
      </div>
    </section>
  );
}
