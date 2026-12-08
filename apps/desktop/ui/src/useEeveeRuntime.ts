import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  MissionControlSnapshot,
  EeveeStateEvent,
  EeveeVisualState,
  OwnerMemorySettings,
  OwnerNavigationSettings,
  TauriEvent,
} from "./types";
import { useRealtimeVoice } from "./useRealtimeVoice";
import { createConfiguredSpeechPlayer, fetchSpeechToken } from "./localTts";
import {
  ElevenLabsPcmSpeechPlayer,
  type SpeechPlayer,
  ClaudeVoiceSession,
  type VoiceConnectionOwnership,
  type VoiceDiagnostics,
  type VoiceNarrationEvent,
  type VoiceNarrationSegment,
} from "./hermesVoice";
import type {
  RecommendationProactivity,
} from "./recommendationModel";
import type { MemoryMutationAction } from "./memoryModel";
import {
  acknowledgeFullOpeningBrief,
  acknowledgeOpeningJobs,
  acknowledgeOpeningMonitors,
  acknowledgeOpeningStories,
  changedOpeningMonitors,
  localDayKey,
  quietAwareActivationGreetingGate,
  readOpeningReceipt,
  shouldDeliverFullBrief,
  unseenOpeningJobs,
  unseenPressingStories,
} from "./greetingModel";
import { createSpeechQueue } from "./speechQueue";
import {
  buildOpening,
  type MonitoredProperty,
  type OvernightJob,
  type ScheduleBlock,
} from "./openingSequence";
import { pressingStories } from "./pressingNews";
import { createSpeechFloor, type SpeechClaimant } from "./speechFloor";
import { nightWatch, quietHoursGate } from "./quietHours";
import { claimUnsolicitedVoice } from "./unsolicitedVoice";
import { deliverNudge, NUDGE_FRESHNESS_MS} from "./careNudge";
import { wakeWordHeardIn } from "./wakeConfirmation";
import type { MicrophoneGrant } from "./microphoneGrant";

/**
 * How long a "you're back" greeting is still worth saying.
 *
 * Two minutes, matching `ReturnThresholds::notice_window_ms` in the runtime,
 * which refuses to notice a return older than that for exactly this reason:
 * greeting him for something that happened twenty minutes ago reads as
 * confusion rather than attention. The runtime enforced it at the decision and
 * nothing enforced it at the delivery, so a greeting stuck behind the opening
 * rundown was said whenever the queue happened to clear.
 */
/**
 * The one speech queue this process has.
 *
 * Module state for the same reason `quietHoursGate` is: this hook remounts, and
 * a per-mount queue means a per-mount VOICE. See the note at its use site.
 */
/**
 * The things he watches that have actually changed.
 *
 * One property today. He named the shape and said the membership grows —
 * "the shopify app (applicable in the future) ... and any other thing I have
 * that I need her to monitor in the future" — so this returns a list and adding
 * a property is a case here rather than a change to `buildOpening`.
 *
 * A property with nothing to report is LEFT OUT, not reported as unchanged.
 * Four "no change" lines is exactly the wall of talk he is objecting to.
 */
export function monitoredUpdates(
  state: MissionControlSnapshot | null,
): MonitoredProperty[] {
  const monitors: MonitoredProperty[] = [];

  // The YouTube channel, from the analytics the runtime already collects.
  // Only a metric that carries a real value: an unavailable source is a gap in
  // her knowledge, not news about his channel.
  const channel = (state?.analytics?.snapshots ?? []).find(
    (snapshot) =>
      snapshot.source_id === "eevee.youtube-analytics"
      && snapshot.availability === "available"
      && snapshot.receipt_verified
      && !snapshot.fixture
      && snapshot.value !== null
      && snapshot.value !== undefined
      && String(snapshot.value).trim() !== "",
  );
  if (channel) {
    monitors.push({
      name: "the YouTube channel",
      update: `${channel.metric_name}: ${String(channel.value)}${
        channel.unit ? ` ${channel.unit}` : ""
      }`,
    });
  }

  return monitors;
}

export const DEPUTY_ACK_RETRY_BASE_MS = 1_000;
export const DEPUTY_ACK_RETRY_MAX_MS = 60_000;

/**
 * One background acknowledgement loop per spoken deputy report.
 *
 * The delay is exponentially backed off and capped, while attempts continue
 * until the durable Rust transition succeeds. The same job id can be offered
 * again every minute by Rust; keying this map prevents those offers from
 * multiplying timers or invokes.
 */
export function createDeputyAcknowledgementRetrier(
  schedule: (retry: () => void, delayMs: number) => void = (retry, delayMs) => {
    window.setTimeout(retry, delayMs);
  },
) {
  const pending = new Map<
    string,
    {
      attempt: () => Promise<unknown>;
      onFailure: (attempt: number, retryInMs: number) => void;
      onSuccess: () => void;
      failures: number;
    }
  >();

  const run = (jobId: string) => {
    const entry = pending.get(jobId);
    if (!entry) return;
    void Promise.resolve()
      .then(entry.attempt)
      .then(
        () => {
          if (pending.get(jobId) !== entry) return;
          pending.delete(jobId);
          entry.onSuccess();
        },
        () => {
          if (pending.get(jobId) !== entry) return;
          entry.failures += 1;
          const retryInMs = Math.min(
            DEPUTY_ACK_RETRY_BASE_MS * 2 ** Math.min(entry.failures - 1, 16),
            DEPUTY_ACK_RETRY_MAX_MS,
          );
          entry.onFailure(entry.failures, retryInMs);
          schedule(() => run(jobId), retryInMs);
        },
      );
  };

  return {
    acknowledge(
      jobId: string,
      attempt: () => Promise<unknown>,
      onFailure: (attempt: number, retryInMs: number) => void,
      onSuccess: () => void,
    ): boolean {
      if (pending.has(jobId)) return false;
      pending.set(jobId, { attempt, onFailure, onSuccess, failures: 0 });
      run(jobId);
      return true;
    },
    pending(jobId: string): boolean {
      return pending.has(jobId);
    },
  };
}

const sharedSpeechQueue = createSpeechQueue();

/** Keep routine proactive speech out of a live owner conversation. */
export const OWNER_CONVERSATION_QUIET_MS = 90_000;

export function proactiveSpeechDelay(
  now: number,
  holdUntil: number,
  urgent: boolean,
): number {
  return urgent ? 0 : Math.max(0, holdUntil - now);
}
const sharedDeputyAcknowledgementRetrier = createDeputyAcknowledgementRetrier();

/**
 * Which mount currently owns the runtime's side effects.
 *
 * A shared queue stops nine mounts from holding nine separate lines. It does
 * not stop nine mounts from each opening a realtime socket, arming the wake
 * word, and registering a full set of event listeners — which is the other half
 * of the same log: nine `wake word armed` in one second, and every Rust event
 * delivered nine times to nine handlers.
 *
 * So exactly one mount runs them. The claim is a plain module variable rather
 * than a ref because the whole point is that it outlives any single instance,
 * and it is released on unmount so React's own mount/unmount/mount cycle hands
 * ownership cleanly to the survivor.
 */
let runtimeOwner: symbol | null = null;

export const RETURN_GREETING_FRESHNESS_MS = 2 * 60_000;

/**
 * How long a remark about his work is still news.
 *
 * Four minutes, matching the care nudge. The comment at that call site already
 * said a remark about a build that broke twenty minutes ago is history; this is
 * that sentence written as a number the queue can act on.
 */
export const WORK_NOTICED_FRESHNESS_MS = 4 * 60_000;
/** A screen transition is useful now, not after the owner has moved on. */
export const SCREEN_FOLLOWUP_FRESHNESS_MS = 45_000;

export const EEVEE_ACTIVATE_VOICE_EVENT = "eevee://activate-voice";
/** One thing worth saying, decided by the runtime without being asked. */
export const EEVEE_CARE_NUDGE_EVENT = "eevee://care-nudge";
export const EEVEE_REMINDER_EVENT = "eevee://reminder";
/** A booked event is close; she gives him the lead time. */
export const EEVEE_EVENT_LEAD_EVENT = "eevee://event-lead";
export const EEVEE_WAKE_EVENT = "eevee://wake";
export const EEVEE_DEPUTY_EVENT = "eevee://deputy-finished";
/** One durable, generation-bound repair lifecycle update. */
export const EEVEE_REPAIR_STATUS_EVENT = "eevee://repair-status";
/** He has just sat back down after being away a while. */
export const EEVEE_RETURN_EVENT = "eevee://owner-returned";
/** Something about his actual work changed — a suite, a branch, a pile of edits. */
export const EEVEE_WORK_NOTICE_EVENT = "eevee://work-noticed";
/** A material transition in the manual UI walkthrough currently in progress. */
export const EEVEE_SCREEN_FOLLOWUP_EVENT = "eevee://screen-followup";
export const SCREEN_FOLLOWUP_EVENT_PREFIX = "[eevee-screen-followup-v1]\n";
/** She has decided something will not keep. See `eevee.owner.interject`. */
export const EEVEE_INTERJECT_EVENT = "eevee://interject";

export interface DeputySpeechEvent {
  kind: "finished" | "checkin" | "question";
  job_id: string | null;
  brief: string;
  repair_id?: string | null;
  repair_generation?: number | null;
}

export interface RepairStatusEvent {
  repair_id: string;
  generation: number;
  brief: string;
}

export function screenFollowupDelivery(payload: string): {
  brief: string;
  identity: string;
} | null {
  if (typeof payload !== "string" || !payload.startsWith(SCREEN_FOLLOWUP_EVENT_PREFIX)) {
    return null;
  }
  try {
    const event = JSON.parse(payload.slice(SCREEN_FOLLOWUP_EVENT_PREFIX.length)) as {
      guidance_id?: unknown;
      observation?: { state_digest?: unknown };
    };
    const guidanceId = typeof event.guidance_id === "string" ? event.guidance_id.trim() : "";
    const stateDigest = typeof event.observation?.state_digest === "string"
      ? event.observation.state_digest.trim()
      : "";
    if (guidanceId === "" || stateDigest === "") return null;
    return {
      brief: payload,
      identity: `screen-followup:${guidanceId}:${stateDigest}`,
    };
  } catch {
    return null;
  }
}

export interface RepairStatusDelivery {
  identity: string;
  brief: string;
  acknowledgement: {
    command: "acknowledge_repair_notice";
    args: { repairId: string; generation: number };
  };
}

interface ActivatableRealtimeSession {
  isVoiceActive(): boolean;
  isVoiceCaptureEngaged(): boolean;
  connect(): Promise<unknown | undefined>;
  beginGreetingTurn(ownership: unknown): Promise<boolean>;
}

interface ToggleableRealtimeSession extends ActivatableRealtimeSession {
  disconnect(): void;
}

interface TextRealtimeSession {
  isVoiceActive(): boolean;
  isVoiceCaptureEngaged(): boolean;
  connect(listenForVoice: false): Promise<VoiceConnectionOwnership | undefined>;
  isConnectionOwner(ownership: VoiceConnectionOwnership): boolean;
  syncContext(prompt: string): Promise<void>;
  sendText(text: string, ownership: VoiceConnectionOwnership): boolean;
}

interface PreparedVoiceSession {
  isVoiceActive(): boolean;
  connect(listenForVoice: false): Promise<VoiceConnectionOwnership | undefined>;
  connect(): Promise<VoiceConnectionOwnership | undefined>;
  isConnectionOwner(ownership: VoiceConnectionOwnership): boolean;
  seedPreroll?(pcmBase64: string, rate: number): boolean;
}

/** Prepare Claude silently, then hand the microphone over without overlap. */
export async function openPreparedCascadeVoice(
  session: PreparedVoiceSession,
  stopSocket: () => void,
): Promise<boolean> {
  if (session.isVoiceActive()) return true;
  const prepared = await session.connect(false);
  if (!prepared || !session.isConnectionOwner(prepared)) return false;
  stopSocket();
  const ownership = await session.connect();
  return Boolean(ownership && session.isConnectionOwner(ownership) && session.isVoiceActive());
}

interface BriefCascadeSession {
  isActive(): boolean;
  sendBrief(brief: string): boolean;
  interruptCurrentOutput(): void;
}

interface BriefSocketSession {
  active: boolean;
  phase: string;
  sendBrief(brief: string): boolean;
  interruptSpeech(): void;
}

export interface BriefVoiceSurface {
  path: "cascade" | "socket" | null;
  active: boolean;
  phase: string;
  sendBrief(brief: string): boolean;
  interrupt(): void;
}

/** Route queued speech through Claude whenever that session exists or connects. */
export function selectBriefVoiceSurface(
  cascade: BriefCascadeSession | null,
  cascadePhase: string,
  socket: BriefSocketSession,
): BriefVoiceSurface {
  if (cascade?.isActive()) {
    return {
      path: "cascade",
      active: true,
      phase: cascadePhase,
      sendBrief: (brief) => cascade.sendBrief(brief),
      interrupt: () => cascade.interruptCurrentOutput(),
    };
  }
  if (socket.active) {
    return {
      path: "socket",
      active: true,
      phase: socket.phase,
      sendBrief: (brief) => socket.sendBrief(brief),
      interrupt: () => socket.interruptSpeech(),
    };
  }
  return {
    path: null,
    active: false,
    phase: cascadePhase === "speaking" ? cascadePhase : socket.phase,
    sendBrief: () => false,
    interrupt: () => undefined,
  };
}

export async function submitRealtimeTextCommand(
  session: TextRealtimeSession,
  text: string,
  onVoiceSuperseded: () => Promise<void>,
): Promise<boolean> {
  const wasVoiceActive = session.isVoiceCaptureEngaged();
  const ownership = await session.connect(false);
  if (!ownership) return false;
  if (wasVoiceActive) {
    await onVoiceSuperseded();
    if (!session.isConnectionOwner(ownership)) return false;
  }
  await session.syncContext(text);
  if (!session.isConnectionOwner(ownership)) return false;
  return session.sendText(text, ownership);
}

/**
 * Whether a rejected transition means "she is already listening".
 *
 * The state machine is authoritative and refuses `ListeningStarted` from
 * `Listening`, which is correct — but from the owner's side that is not a
 * failure, it is the summon he just made succeeding twice. Matched on the
 * machine's own wording rather than on an error code because that wording is
 * what it actually produces; if it ever changes, the summon degrades to logging
 * a real error rather than to silently swallowing one.
 */
export function isAlreadyListening(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return /cannot handle ListeningStarted/u.test(message);
}

/**
 * The state events a summon should fire, given where the machine already is.
 *
 * A summon is idempotent: pressing the shortcut means "be listening", not
 * "transition to listening". Three cases, and only the first was handled:
 *
 *   - somewhere ordinary -> announce it
 *   - already listening  -> say nothing; she is already up
 *   - stuck in error     -> recover first, *then* announce
 *
 * That last one is not hypothetical. The unguarded version threw on the second
 * case, the catch answered by raising `failure_raised`, and the machine landed
 * in `error` — where every later press failed too. One press broke the shortcut
 * until restart, which is why it read as "the hotkey doesn't work" when the
 * hotkey had been working the whole time.
 */
export function summonTransitions(current: EeveeVisualState): EeveeStateEvent[] {
  if (current === "listening") return [];
  if (current === "error") return ["recovered", "listening_started"];
  return ["listening_started"];
}

// `activateRealtimeFromShortcut` stood here: connect, then greet through
// `beginGreetingTurn` — the one-line presence greeting. It marked the shared
// greeting gate as it spoke, so on the shortcut door the composed opening —
// greeting, monitors, the day walked, anything pressing — never fired: the
// gate it checks had already been spent by a different, thinner greeting. One
// door greeting one way and two doors another is exactly how the opening kept
// coming out different every morning. Every door now connects bare and greets
// through `greetOnSummon`, which is the opening he dictated.

/** What is known about a wake moment at the point a greeting is decided. */
export interface WakeMoment {
  /** The phrase answers without waiting to be justified — `hey Eevee` does. */
  unprompted: boolean;
  /** The wake moment as the transcriber heard it, empty when it heard nothing. */
  transcript: string;
  /** `classify_wake_intent`'s verdict, for the bare word that waits for one. */
  addressed?: boolean;
}

/**
 * Has this wake actually been confirmed enough to greet him?
 *
 * # Why the wake word was the one door that opened in silence
 *
 * The shortcut and the microphone button both call `greetOnSummon` the moment
 * their path opens, and the doc on that ref claimed the wake word did too. It
 * did not — the wake listener opened a conversation, made the summon
 * transitions and never greeted. So the door whose entire point is that he does
 * not have to touch the machine was the only one where nothing happened until
 * he spoke first, which is the opposite of what he asked for: "she wakes and
 * leads".
 *
 * It cannot be fixed by adding the same call to the wake listener, and that is
 * the whole content of this function. `hey_friday.onnx` fires on cadence rather
 * than words — "stay Eevee" scores 0.9852 and "they tried it" 0.9418, both
 * above the shipped threshold and above the quietest genuine "hey, Eevee" at
 * 0.8227; the measurements are in `wakeConfirmation.ts`. Greeting at the wake
 * event means reading a rundown aloud at an empty room that happened to say
 * "they tried it". So a wake greets only once something AFTER the sound says it
 * was really her being addressed, and each phrase has its own such thing:
 *
 *   - the bare word arms the microphone silently and `classify_wake_intent`
 *     rules on the first thing he says. That layer exists for exactly this
 *     question, so its verdict is the confirmation — and it decides standing
 *     down as well, because "he was not talking to her" and "do not greet" are
 *     one fact and splitting them into two conditions is how one of them drifts.
 *   - `hey Eevee` skips that layer for LISTENING, and now asks it before
 *     GREETING. See below.
 *
 * # Why her name in the transcript is not enough on its own
 *
 * The first version of this gated the `hey Eevee` greeting on `wakeWordHeardIn`
 * alone, and that does not work: it tokenises and asks whether any word IS her
 * name, so "stay Eevee" (0.9852), "make Eevee" (0.8620) and "played Eevee"
 * (0.7286) — three of the seven measured false accepts in `wakeConfirmation.ts`
 * — all pass it. Three of the exact sounds this function exists to filter would
 * have had her read his morning out at an empty kitchen.
 *
 * So the name is necessary and NOT sufficient. It stays as a cheap pre-filter,
 * because it settles "they tried it" without a model round-trip. The authority
 * is `addressed`, from the one layer built to answer this question, and both
 * phrasings now go through it.
 *
 * What is deliberately NOT changed: listening is still never gated on any of
 * this. Gating LISTENING risks making her deaf, which is far worse than
 * answering a stray sentence. Gating the GREETING costs a greeting — she is
 * still listening, still answers whatever he asks next, and merely does not
 * open her mouth first. A false accept must cost silence, never a monologue.
 */
export function wakeEarnsGreeting(wake: WakeMoment): boolean {
  // A transcript that carries no version of her name settles it cheaply. An
  // EMPTY transcript is "no evidence" rather than evidence of a false accept,
  // so it falls through to the verdict below — which, being absent, also
  // declines. Silence keeps the microphone open and does not start a greeting.
  if (wake.transcript.trim().length > 0 && !wakeWordHeardIn(wake.transcript)) {
    return false;
  }
  return wake.addressed === true;
}

/**
 * May the speech drain try to open a session again?
 *
 * The drain opens a session when an unprompted line has nothing to speak
 * through — and a failing open flips the phase, the phase change re-runs the
 * drain, and the drain opens again. With a fast failure that loop ran at
 * hundreds of attempts per second: the owner's log holds 235 identical
 * "unavailable" lines in one second, each attempt leaking a ceiling timer
 * that came back as a 232-line burst four minutes later. Eevee flagged the
 * storm herself, from her own log, as her next night's work.
 *
 * Thirty seconds, and only for the DRAIN's attempts: a summon he makes
 * himself goes through other doors and stays instant. An unprompted line
 * waiting half a minute for the next try costs nothing — its freshness limit
 * already decides when waiting becomes expiry.
 */
export const UNPROMPTED_START_RETRY_MS = 30_000;

export function shouldAttemptUnpromptedStart(
  nowMs: number,
  lastAttemptMs: number | null,
): boolean {
  return lastAttemptMs === null || nowMs - lastAttemptMs >= UNPROMPTED_START_RETRY_MS;
}

/** Whether the local modular ear opened. */
export type VoicePathTaken = "cascade" | null;

export interface VoicePaths {
  /** Local capture/transcription feeding Eevee's unified cognition. */
  cascade: () => Promise<boolean>;
  /** Close any legacy realtime socket left open by an older session. */
  stopSocket?: () => void;
  log: (message: string) => void;
}

/**
 * Open a conversation only through the modular local ear.
 *
 * # Why this is one function rather than four call sites
 *
 * There are four doors into the same capability — the wake word, the global
 * shortcut, the microphone button, and the text box — and until now each one
 * decided for itself which path to open. Three of them chose the realtime
 * socket, which is how the owner spent weeks talking to `gpt-realtime` with the
 * Rust manifest and no browser, terminal, files or web, while every fix that
 * gave Eevee "access to everything" was applied to the cascade behind it and
 * never once ran.
 *
 * Nothing tested the choice, because the choice was four copies of an `if`
 * inside a React hook. That is the actual defect this function exists to fix:
 * not the ordering, which is one line, but the fact that the ordering was
 * unpinnable.
 *
 * A large speech-to-speech model is deliberately not a microphone fallback.
 * If the local capture path is unavailable, this returns `null` and the app
 * reports that failure. Ambient noise must never be able to buy an expensive
 * realtime session merely because a local component stopped working.
 */
export async function openVoiceConversation(paths: VoicePaths): Promise<VoicePathTaken> {
  try {
    if (await paths.cascade()) {
      try {
        paths.stopSocket?.();
      } catch (error) {
        paths.log(`realtime socket could not close after cascade opened: ${String(error)}`);
      }
      return "cascade";
    }
    paths.log("local modular voice path did not open; microphone remains closed");
  } catch (error) {
    paths.log(`local modular voice path failed: ${String(error)}`);
  }
  return null;
}

let voiceOpeningQueue: Promise<void> = Promise.resolve();

/** Serialize wake, shortcut, button, and proactive voice openings. */
export function coordinateVoiceOpening(paths: VoicePaths): Promise<VoicePathTaken> {
  const attempt = voiceOpeningQueue.then(() => openVoiceConversation(paths));
  voiceOpeningQueue = attempt.then(
    () => undefined,
    () => undefined,
  );
  return attempt;
}

/** Open the speaker-only Claude path; proactive speech must never open a mic. */
export function coordinateProactiveSpeech(
  session: PreparedVoiceSession | null,
  log: (line: string) => void,
): Promise<boolean> {
  const attempt = voiceOpeningQueue.then(async () => {
    if (!session) return false;
    try {
      const ownership = await session.connect(false);
      return Boolean(ownership && session.isConnectionOwner(ownership));
    } catch (error) {
      log(`speaker-only Claude session failed: ${String(error)}`);
      return false;
    }
  });
  voiceOpeningQueue = attempt.then(
    () => undefined,
    () => undefined,
  );
  return attempt;
}

interface VoiceCaptureUiActions {
  start(): void;
  stop(): void;
}

/**
 * Apply a UI voice command without ever turning a stop request into a start.
 *
 * The old listener compared `mute_voice` with whether Eevee had a *speaker*.
 * A proactive brief opens Claude with `connect(false)`, so the speaker can be
 * active while no microphone is. Calling a toggle from that state inverted a
 * mute request into a fresh capture request — including a Continuity iPhone
 * microphone prompt. Start and stop are separate, idempotent actions here so a
 * stale or background event cannot cross that boundary.
 */
export function applyVoiceCaptureUiAction(
  action: string,
  captureEngaged: boolean,
  handlers: VoiceCaptureUiActions,
): boolean {
  if (action === "mute_voice") {
    if (captureEngaged) handlers.stop();
    return true;
  }
  if (action === "unmute_voice") {
    if (!captureEngaged) handlers.start();
    return true;
  }
  return false;
}

export async function toggleRealtimeVoiceCapture(
  session: ToggleableRealtimeSession,
  transitionState: (event: EeveeStateEvent, reason: string) => Promise<unknown>,
  setRecording: (recording: boolean) => void,
): Promise<boolean> {
  if (session.isVoiceCaptureEngaged()) {
    session.disconnect();
    setRecording(false);
    await transitionState("listening_stopped", "manual Claude voice conversation stopped");
    return false;
  }
  await transitionState("listening_started", "manual Claude voice conversation started");
  setRecording(true);
  const ownership = await session.connect();
  const active = Boolean(ownership && session.isVoiceActive());
  setRecording(active);
  return active;
}

export type GoalExecutionAction = "pause" | "cancel" | "resume";
export type TaskPriority = "critical" | "high" | "normal" | "low" | "background";
export type RecommendationDisposition = "accept" | "reject" | "dismiss";
export type ProjectHealthResourceId = "eevee_project_health_report";

export function goalExecutionCommand(
  action: GoalExecutionAction,
  goalId: string,
  expectedRevision: number,
) {
  return {
    command: action === "cancel"
      ? "cancel_goal_execution"
      : action === "pause"
        ? "pause_goal_execution"
        : "resume_goal_execution",
    args: { goalId, expectedRevision },
  } as const;
}

export function reprioritizeGoalCommand(
  goalId: string,
  priority: TaskPriority,
  expectedRevision: number,
) {
  return {
    command: "reprioritize_goal_execution",
    args: { goalId, priority, expectedRevision },
  } as const;
}

export function allGoalExecutionCommand(
  action: "pause" | "resume",
  expectedRevision: number,
) {
  return {
    command: action === "pause" ? "pause_all_goal_execution" : "resume_all_goal_execution",
    args: { expectedRevision },
  } as const;
}

export function runtimeInspectionGoalCommand() {
  return {
    command: "start_goal_execution",
    args: {
      ownerRequest: "Verify Eevee runtime health",
      objective: "Inspect Eevee runtime and verify it is ready",
      toolId: "eevee.runtime.inspect",
      arguments: {},
    },
  } as const;
}

export function plannedGoalCommand(ownerRequest: string, objective: string) {
  return {
    command: "start_planned_goal_execution",
    args: { ownerRequest, objective },
  } as const;
}

export function runtimeInspectionAgentCommand() {
  return {
    command: "start_runtime_agent_inspection",
    args: {},
  } as const;
}

export function ownerNavigationSettingsCommand(
  settings: OwnerNavigationSettings,
  expectedRevision: number,
) {
  return {
    command: "update_owner_navigation_settings",
    args: { settings, expectedRevision },
  } as const;
}

export function recommendationRefreshCommand(expectedRevision: number) {
  return {
    command: "refresh_recommendations",
    args: { expectedRevision },
  } as const;
}

export function recommendationProactivityCommand(
  proactivity: RecommendationProactivity,
  expectedRevision: number,
) {
  return {
    command: "set_recommendation_proactivity",
    args: { proactivity, expectedRevision },
  } as const;
}

export function recommendationDispositionCommand(
  recommendationId: string,
  disposition: RecommendationDisposition,
  expectedRevision: number,
) {
  return {
    command: "set_recommendation_disposition",
    args: { recommendationId, disposition, expectedRevision },
  } as const;
}

export function recommendationExecutionCommand(
  recommendationId: string,
  expectedRevision: number,
) {
  return {
    command: "execute_recommendation",
    args: { recommendationId, expectedRevision },
  } as const;
}

export function recommendationEvidenceCommand(
  recommendationId: string,
  expectedRevision: number,
) {
  return {
    command: "present_recommendation_evidence",
    args: { recommendationId, expectedRevision },
  } as const;
}

export function ownerMemorySettingsCommand(
  settings: OwnerMemorySettings,
  expectedRevision: number,
) {
  return {
    command: "update_owner_memory_settings",
    args: { settings, expectedRevision },
  } as const;
}

export function memoryRecordMutationCommand(
  memoryId: string,
  action: MemoryMutationAction,
  expectedRevision: number,
  correctionContent?: string,
  reason?: string,
) {
  return {
    command: "mutate_memory_record",
    args: {
      memoryId,
      action,
      expectedRevision,
      ...(correctionContent === undefined ? {} : { correctionContent }),
      ...(reason === undefined ? {} : { reason }),
    },
  } as const;
}

export function localAnalyticsRefreshCommand(expectedRevision: number) {
  return {
    command: "refresh_local_analytics",
    args: { expectedRevision },
  } as const;
}

export function createSafeHealthScheduleCommand(expectedRevision: number) {
  return {
    command: "create_safe_health_schedule",
    args: { expectedRevision },
  } as const;
}

export function cancelScheduleCommand(
  scheduleId: string,
  expectedRevision: number,
) {
  return {
    command: "cancel_schedule",
    args: { scheduleId, expectedRevision },
  } as const;
}

export function cancelScheduledJobCommand(
  jobId: string,
  expectedRevision: number,
) {
  return {
    command: "cancel_scheduled_job",
    args: { jobId, expectedRevision },
  } as const;
}

export function deputyReportAcknowledgementCommand(
  event: DeputySpeechEvent,
) {
  if (event.kind !== "finished" || !event.job_id) return null;
  const hasRepairId = event.repair_id !== undefined && event.repair_id !== null;
  const hasRepairGeneration =
    event.repair_generation !== undefined && event.repair_generation !== null;
  if (hasRepairId !== hasRepairGeneration) return null;
  if (hasRepairId && hasRepairGeneration) {
    const repairId = validRepairId(event.repair_id) ? event.repair_id : null;
    const repairGeneration = validRepairGeneration(event.repair_generation)
      ? event.repair_generation
      : null;
    if (repairId === null || repairGeneration === null) return null;
    return {
      command: "acknowledge_deputy_report",
      args: {
        jobId: event.job_id,
        repairId,
        repairGeneration,
      },
    } as const;
  }
  return {
    command: "acknowledge_deputy_report",
    args: { jobId: event.job_id },
  } as const;
}

/**
 * Repair deputy speech and the later repair-status lane describe the same
 * durable generation, so they must share one queue and retry identity.
 * Ordinary deputies keep their established job-bound identity.
 */
export function deputySpeechIdentity(event: DeputySpeechEvent): string | undefined {
  if (validRepairId(event.repair_id) && validRepairGeneration(event.repair_generation)) {
    return `repair:${event.repair_id}:${event.repair_generation}`;
  }
  return event.job_id ? `deputy:${event.job_id}` : undefined;
}

const MAX_REPAIR_STATUS_BRIEF_CHARACTERS = 480;
const MAX_REPAIR_ID_CHARACTERS = 200;

function validRepairId(value: unknown): value is string {
  return typeof value === "string"
    && value.length > 0
    && value.length <= MAX_REPAIR_ID_CHARACTERS
    && /^[A-Za-z0-9._-]+$/.test(value);
}

function validRepairGeneration(value: unknown): value is number {
  return typeof value === "number"
    && Number.isSafeInteger(value)
    && value >= 0
    && value <= 0xffff_ffff;
}

/** Only durable repair speech is re-offered after a quiet-hours drop. */
export function repairSpeechBlockedByQuietHours(
  identity: string | undefined,
  mayInterrupt: boolean,
): boolean {
  return identity?.startsWith("repair:") === true && !mayInterrupt;
}

/** Bind acknowledgement to the exact repair generation Rust offered. */
export function repairStatusAcknowledgementCommand(event: RepairStatusEvent) {
  if (!validRepairId(event.repair_id) || !validRepairGeneration(event.generation)) {
    return null;
  }
  return {
    command: "acknowledge_repair_notice",
    args: { repairId: event.repair_id, generation: event.generation },
  } as const;
}

/**
 * Convert the typed host event into one bounded, identity-stable speech item.
 * The host supplies the lifecycle wording; the UI neither asks a model to
 * reinterpret it nor lets an accidental wall of text into the speech queue.
 */
export function repairStatusDelivery(
  event: RepairStatusEvent,
): RepairStatusDelivery | null {
  const acknowledgement = repairStatusAcknowledgementCommand(event);
  if (!acknowledgement || typeof event.brief !== "string") return null;
  const rawBrief = event.brief.trim();
  if (rawBrief === "") return null;
  const characters = Array.from(rawBrief);
  const brief = characters.length <= MAX_REPAIR_STATUS_BRIEF_CHARACTERS
    ? rawBrief
    : `${characters.slice(0, MAX_REPAIR_STATUS_BRIEF_CHARACTERS - 1).join("")}…`;
  return {
    identity: `repair:${event.repair_id}:${event.generation}`,
    brief,
    acknowledgement,
  };
}

export function shouldApplySnapshotRevision(
  currentRevision: number,
  nextRevision: number,
): boolean {
  return Number.isSafeInteger(nextRevision)
    && nextRevision >= 0
    && nextRevision > currentRevision;
}

export function visualStateForVoicePhase(
  baseState: EeveeVisualState,
  phase: VoiceDiagnostics["phase"],
): EeveeVisualState {
  switch (phase) {
    case "listening":
    case "transcribing":
      return "listening";
    case "thinking":
      return "thinking";
    case "speaking":
      return "speaking";
    case "idle":
      return baseState;
  }
}

export async function retainListenerUnlessDisposed(
  registration: Promise<() => void | Promise<void>>,
  isDisposed: () => boolean,
): Promise<(() => void | Promise<void>) | undefined> {
  const unlisten = await registration;
  if (isDisposed()) {
    safelyUnlisten(unlisten);
    return undefined;
  }
  return unlisten;
}

/** WebKit may remove its listener table before an async Tauri unlisten lands. */
export function safelyUnlisten(unlisten?: () => void | Promise<void>): void {
  if (!unlisten) return;
  try {
    void Promise.resolve(unlisten()).catch(() => undefined);
  } catch {
    // The listener is already gone, which is the cleanup's desired state.
  }
}

/**
 * Settle the microphone permission, then arm the wake word — in that order.
 *
 * Exported and dependency-injected because the order IS the fix, and an effect
 * body cannot be tested. The last bug of exactly this shape in this file was a
 * correct helper called wrongly: the argument that carried the fix was dropped
 * at the call site and the tested function went on passing.
 *
 * The helper cannot ask for the microphone itself — background child, no
 * window, no prompt — so if it is spawned first it reads `.notDetermined` and
 * waits for a dialog that will never appear. Asking here first means it reads
 * `.authorized` and arms, because macOS attributes a child to its responsible
 * process, which is the app.
 */
export async function armWakeWordWithMicrophoneGrant(deps: {
  grant: () => Promise<MicrophoneGrant>;
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>;
  log: (message: string) => void;
  isDisposed: () => boolean;
}): Promise<void> {
  // Announced BEFORE the ask, because the ask has no deadline. macOS shows the
  // permission prompt and waits for a human; if nobody is at the machine it
  // waits all night, and until it is answered there is no helper, no error and
  // nothing in the log. That silence is indistinguishable from a hang — which
  // is exactly how the first attempt at this fix read on his machine.
  await deps
    .invoke("report_microphone_state", { state: "asking", reason: null })
    .catch(() => undefined);
  deps.log("asking for the microphone");
  const grant = await deps.grant();
  if (deps.isDisposed()) return;
  // Reported either way. On a refusal there is no helper to report anything,
  // so without this `wake_word_status` says "not listening" with no reason
  // attached — the answer that sends him hunting.
  await deps
    .invoke("report_microphone_state", {
      state: grant.granted ? "granted" : "refused",
      reason: grant.granted ? null : grant.reason,
    })
    .catch(() => undefined);
  if (!grant.granted) {
    deps.log(`wake word not listening: ${grant.reason}`);
    return;
  }
  if (deps.isDisposed()) return;
  await deps.invoke("start_wake_word");
  deps.log("wake word armed");
}

const invoke = async <T,>(command: string, args?: Record<string, unknown>): Promise<T> => {
  if (!window.__TAURI__) throw new Error("Eevee runtime is unavailable outside Tauri");
  return window.__TAURI__.core.invoke<T>(command, args);
};

export interface EeveeRuntimeOptions {
  /** Live assistant-voice amplitude (0..1) while the realtime session plays audio. */
  onAudioLevel?: (level: number) => void;
  /**
   * Narrow UI-intent intercept for spoken commands; return true to claim the
   * utterance so no Claude turn starts (see ClaudeVoiceOptions.onOwnerCommand).
   */
  onOwnerCommand?: (text: string) => boolean;
  /** What is on screen, read at the moment each prompt is built. */
  onScreenState?: () => import("./screenState").ScreenState | null;
  /**
   * The news the ambient HUD currently holds, for the opening's third beat.
   *
   * A provider rather than a value: the opening is built inside a long-lived
   * effect, and a value captured at mount would be whatever the feed held
   * before it had fetched anything.
   */
  latestNews?: () => readonly import("./ambientHud").AmbientNewsItem[];
  /** Release any observe-only microphone before the conversational ear opens. */
  onBeforeVoiceCaptureStart?: () => void;
}

export interface RuntimeSurfaceReading {
  connected: boolean;
  issue: string | null;
}

/** Keep Mission Control transport health separate from voice degradation. */
export function runtimeSurfaceReading(
  snapshot: MissionControlSnapshot | null,
  runtimeError: string | null,
  voiceError: string | null | undefined,
): RuntimeSurfaceReading {
  return {
    connected: snapshot !== null && runtimeError === null,
    issue: runtimeError ?? voiceError ?? null,
  };
}

export function useEeveeRuntime(options?: EeveeRuntimeOptions) {
  const [snapshot, setSnapshot] = useState<MissionControlSnapshot | null>(null);
  /**
   * The latest snapshot, readable from callbacks that outlive a render.
   *
   * The opening is composed inside a socket callback, which closes over
   * whatever `snapshot` was when it was registered — stale by definition.
   */
  const snapshotRef = useRef<MissionControlSnapshot | null>(null);
  snapshotRef.current = snapshot;
  const [runtimeError, setRuntimeError] = useState<string | null>(null);
  const [recording, setRecording] = useState(false);
  /** Eevee's reply while it is still being written, before it is persisted. */
  const [streamingReply, setStreamingReply] = useState("");
  /*
   * The draft-hold heuristic that used to wrap this setter (a 1200ms settle
   * timer plus a 48-character floor, owner 2026-08-07: "she starts typing,
   * then deletes what she says... like 5 times") is gone. The session now
   * fixes the cause instead of the symptom: once a turn reaches for a tool it
   * stops pushing drafts altogether and raises `composing` until the finished
   * answer lands whole, so every push that still arrives here is meant for
   * the screen exactly as sent.
   */
  /** True while a tool round is underway and the draft is deliberately quiet. */
  const [composing, setComposing] = useState(false);
  const [realtime, setRealtime] = useState<VoiceDiagnostics>({
    state: "disconnected",
    phase: "idle",
    engine: "E.E.V.E.E. Presence",
    transcriptionModel: "scribe_v2_realtime",
    voiceId: "gJx1vCzNCD1EQHT212Ls",
    ttsModel: "eleven_flash_v2_5",
    toolCalls: [],
    speechStarts: 0,
    speechStops: 0,
  });
  const realtimeSession = useRef<ClaudeVoiceSession | null>(null);
  const ownerConversationHoldUntil = useRef(0);
  const proactiveRetryTimer = useRef<number | undefined>(undefined);
  /** Commit durable delivery only after the corresponding audio actually ends. */
  const pendingSpokenAcknowledgement = useRef<(() => void) | undefined>(undefined);
  /**
   * The speech-to-speech path, tried before the cascade.
   *
   * One socket carrying audio both ways, so Eevee hears him over her own voice
   * and stops because she heard him — rather than the old arrangement, where
   * the microphone closed while she spoke and interruption had to be simulated
   * after the fact. Measured at 0.88s to first audio against several seconds
   * for the cascade.
   *
   * `ClaudeVoiceSession` above is kept as the fallback. If the socket will not
   * open — no key, no network, model unavailable — a worse Eevee is enormously
   * better than a silent one.
   */
  /**
   * `realtimeVoice.start`, reachable from the shortcut listener.
   *
   * The listener is installed once, in an effect that must not re-run on every
   * render, so it cannot close over the hook's callback directly without going
   * stale. A ref is the seam.
   */
  const realtimeStarter = useRef<() => Promise<boolean>>(async () => false);
  /** The other half, for standing down after a wake that was not for her. */
  const realtimeStopper = useRef<() => void>(() => undefined);
  /**
   * True between a bare-"Eevee" wake and the first thing he says.
   *
   * "Hey Eevee" is distinctive and answers straight away. "Eevee" is an
   * ordinary English word, so that wake arms the microphone without making a
   * sound and this flag marks the turn whose transcript has to justify it.
   */
  const pendingWakeIntent = useRef(false);
  /**
   * An unprompted wake whose transcript has not been looked at yet.
   *
   * Separate from `pendingWakeIntent`, which is the bare-`Eevee` gate: this
   * one records rather than decides. See `wakeConfirmation.ts`.
   */
  const unpromptedWakePending = useRef(false);
  /**
   * Audio captured before the wake, waiting for a socket to put it in.
   *
   * Cleared as it is taken: handing the same pre-roll to a second session
   * would replay a request he already made.
   */
  const pendingPreroll = useRef<{ pcm: string; rate: number } | null>(null);
  /** Legacy socket speech player, retained only to close an older live session. */
  const realtimeSpeaker = useRef<SpeechPlayer | null>(null);
  if (realtimeSpeaker.current === null) {
    // Local voice when the Phase 10 flag is on, ElevenLabs otherwise.
    realtimeSpeaker.current = createConfiguredSpeechPlayer(
      () => new ElevenLabsPcmSpeechPlayer(),
    );
  }

  const realtimeVoice = useRealtimeVoice({
    invoke: <T,>(command: string, args?: Record<string, unknown>) => invoke<T>(command, args),
    speak: async (phrase: string) => {
      const token = await fetchSpeechToken(
        <T,>(command: string, args?: Record<string, unknown>) => invoke<T>(command, args),
      );
      await realtimeSpeaker.current!.speak(
        phrase,
        token,
        (level) => onAudioLevel.current?.(level),
      );
    },
    stopSpeaking: () => realtimeSpeaker.current?.stop(),
    onEmergencyPrompt: (prompt, channel) => {
      if (channel !== "spoken" || prompt !== "Are you sure?") {
        log(`refused non-canonical realtime emergency prompt (${channel})`);
        return;
      }
      // The backend challenge owns the floor. It never enters the model and
      // therefore cannot be expanded, paraphrased, or turned into action by a
      // generated response.
      pendingSpokenAcknowledgement.current = undefined;
      speechQueue.current.clear();
      realtimeSpeaker.current?.stop();
      setStreamingReply(prompt);
      void fetchSpeechToken(
        <T,>(command: string, args?: Record<string, unknown>) => invoke<T>(command, args),
      )
        .then((token) => realtimeSpeaker.current!.speak(
          prompt,
          token,
          (level) => onAudioLevel.current?.(level),
        ))
        .catch((error) => log(`realtime emergency prompt failed: ${String(error)}`));
    },
    onEmergencyState: (receipt) => {
      log(
        `realtime emergency state ${receipt.state}; action_ready=${receipt.action_ready}; `
        + `external_action=${receipt.external_action_performed}`,
      );
    },
    // He talked over her, so the backlog behind her sentence is stale by
    // definition — a care nudge or a headline queued a minute ago is not what
    // he interrupted her to hear. Dropping is right here, and only here: every
    // other refusal in this file HOLDS the line, because dropping is what
    // silently binned his rundown once already. An interruption is the one
    // case where the moment itself is gone.
    onOwnerInterrupted: () => {
      pendingSpokenAcknowledgement.current = undefined;
      speechQueue.current.clear();
    },
    onAssistantText: (text) => setStreamingReply(text),
    onLevel: (level) => onAudioLevel.current?.(level),
    onUnavailable: (reason) => {
      log(`legacy realtime voice unavailable: ${reason}`);
    },
    // The microphone let go on its own — the follow-up window lapsed, or the
    // socket dropped. Whatever this hook believes about listening has to
    // follow, or the HUD claims she can hear him while the device is shut and
    // Escape re-opens it instead of closing it.
    takePreroll: () => {
      const audio = pendingPreroll.current;
      pendingPreroll.current = null;
      // Carries its rate with it. The socket refuses to append audio at a rate
      // its input buffer was not opened for, rather than garbling the one
      // moment the pre-roll exists to rescue.
      return audio;
    },
    onDisarmed: (reason) => {
      log(`realtime disarmed (${reason})`);
      pendingSpokenAcknowledgement.current = undefined;
      if (speechQueue.current.speaking()) {
        speechQueue.current.finished();
        drainSpeech.current();
      }
      setRecording(false);
      // A bare-"Eevee" wake that was never justified dies with the session
      // rather than gating whatever he says after the NEXT wake.
      pendingWakeIntent.current = false;
      unpromptedWakePending.current = false;
    },
    onOwnerText: (text) => {
      ownerConversationHoldUntil.current =
        Date.now() + OWNER_CONVERSATION_QUIET_MS;
      log(`realtime heard: ${text}`);
      // The instant commands, on the PRIMARY voice path.
      //
      // `onOwnerCommand` was wired into `hermesVoice` — the cascade fallback —
      // and nowhere else, so "stop listening" reached its handler only when the
      // realtime socket had failed to open. On the path he actually uses, the
      // one command whose entire justification is that it must not wait for a
      // model round trip went through a model round trip.
      //
      // Returning early is the point: a command he gave the surface is not a
      // turn for her to answer.
      if (onOwnerCommand.current?.(text) === true) {
        log(`handled locally: ${text}`);
        return;
      }
      // A bare-"Eevee" wake armed the microphone silently. This is the first
      // thing he actually said, and it is the only evidence available for
      // whether he was talking to her at all — the detector heard a sound, and
      // "Eevee" is an ordinary word. If he was not, she lets go without ever
      // having made one.
      if (!pendingWakeIntent.current) {
        // An unprompted "hey Eevee" answers without being justified, which is
        // the point of the phrase — but the detector fires on cadence, not
        // words, and "stay Eevee", "they fried it" and "they tried it" all
        // clear the shipped threshold. See `wakeConfirmation.ts` for the
        // measurements.
        //
        // Listening is still not gated on it: making it a gate depends on the
        // pre-roll reliably carrying the wake word on HIS microphone, and
        // turning that on before it is measured risks making her deaf — far
        // worse than the occasional stray sentence. Every disagreement recorded
        // here is the evidence that turns it into one.
        //
        // The GREETING is gated on it, because that refusal costs nothing but a
        // greeting. See `wakeEarnsGreeting`: this is where the phrase he uses
        // most gets the opening the shortcut has always had, without letting
        // "they tried it" read him a rundown.
        if (unpromptedWakePending.current) {
          unpromptedWakePending.current = false;
          // Her name being in there is not enough — "stay Eevee" and "make
          // Eevee" both carry it and both are measured false accepts. The
          // verdict is what decides, exactly as it does for the bare word.
          // Listening is untouched either way: this branch never stands her
          // down, it only decides whether she speaks first.
          void invoke<{ addressed: boolean }>("classify_wake_intent", {
            utterance: text,
          })
            .then((verdict) => {
              if (
                wakeEarnsGreeting({
                  unprompted: true,
                  transcript: text,
                  addressed: verdict?.addressed,
                })
              ) {
                log(`wake confirmed: ${text}`);
                greetOnSummon.current();
                return;
              }
              log(`unprompted wake not addressed to her, staying quiet: ${text}`);
            })
            .catch(() => undefined);
        }
        return;
      }
      pendingWakeIntent.current = false;
      void invoke<{ addressed: boolean }>("classify_wake_intent", {
        utterance: text,
      })
        .then((verdict) => {
          // One verdict, two consequences: she stays, and she leads. The bare
          // word arms in silence precisely because nothing before this point
          // knows whether he meant her, so this is the first instant at which a
          // greeting is honest — and `quietAwareActivationGreetingGate` inside
          // `greetOnSummon` is what stops a second wake five minutes later from
          // greeting him twice.
          if (
            wakeEarnsGreeting({
              unprompted: false,
              transcript: text,
              addressed: verdict?.addressed,
            })
          ) {
            log(`wake confirmed: ${text}`);
            greetOnSummon.current();
            return;
          }
          log(`wake was overheard, standing down: ${text}`);
          realtimeStopper.current();
          setRecording(false);
        })
        .catch(() => undefined);
    },
    // The floor is given back the moment a turn finishes, so a second
    // unprompted line can follow the first instead of being dropped for the
    // full timeout. The timeout only ever covers a turn that died.
    onExchange: () => {
      // She has actually stopped talking. This is the signal the floor never
      // had — it guessed with a timer, and a long rundown outlived the guess.
      const acknowledge = pendingSpokenAcknowledgement.current;
      pendingSpokenAcknowledgement.current = undefined;
      acknowledge?.();
      speechFloor.current.release();
      speechQueue.current.finished();
      drainSpeech.current();
    },
  });
  const typedSubmissionSequence = useRef(0);
  const snapshotRevision = useRef(-1);
  /** The machine's current visual state, readable from event-listener closures. */
  const visualState = useRef<EeveeVisualState>("sleeping");
  useEffect(() => {
    realtimeStarter.current = realtimeVoice.start;
    realtimeStopper.current = realtimeVoice.stop;
  }, [realtimeVoice.start, realtimeVoice.stop]);
  /**
   * Have Eevee open her mouth first, on a summon she is allowed to greet.
   *
   * The one greeting machinery, for every door — but not at the same moment in
   * each. The shortcut and the microphone button land here as soon as their
   * path opens: his own hand on the machine is the confirmation. The wake word
   * lands here one step later, from `onOwnerText`, once the phrase has actually
   * been confirmed — a keyword spotter that fires on "they tried it" is not
   * allowed to start a rundown on its own, and `wakeEarnsGreeting` carries the
   * reasoning. `quietAwareActivationGreetingGate` is what keeps three doors from
   * producing three greetings. It builds the composed opening in his dictated
   * order — greeting, what he watches, the day walked with what survived the
   * night, anything pressing — each beat a brief over facts, skipped when the
   * facts are absent.
   *
   * The instruction is deliberately a *brief*, not a script. She has the runtime
   * facts now, so telling her to open with one observation produces "Evening.
   * Two hours in Cursor, straight through" rather than a fixed line that gets
   * old by Thursday — which is the same reason the corpus rotates.
   */
  const greetOnSummon = useRef<() => void>(() => undefined);
  const { sendBrief } = realtimeVoice;
  /**
   * Voice state and speech, readable from the event listeners.
   *
   * The listeners are registered once for the life of the hook; depending on
   * `realtimeVoice.phase` directly would tear them down and re-register them
   * every time she started or stopped speaking, which is both wasteful and a
   * way to miss an event during the gap.
   */
  const log = useCallback((message: string) => {
    if (!window.__TAURI__) return;
    void window.__TAURI__.core.invoke("js_log", { message }).catch(() => undefined);
  }, []);

  // One unprompted line at a time. See `speechFloor` — the four proactive
  // sources all fire inside one tick on launch, and `phase` does not turn to
  // "speaking" until a round trip later, so guarding on it let all four
  // through and each cancelled the last mid-sentence.
  const speechFloor = useRef(createSpeechFloor());
  /**
   * One voice line at a time, in order, nothing dropped.
   *
   * See `speechQueue` for why this replaces the floor above rather than
   * tightening it.
   */
  // ONE queue for the process, not one per mount.
  //
  // This was `useRef(createSpeechQueue())`, which gives every mount of this
  // hook its own queue — and this hook mounts many times. His own log, one app
  // open: `wake word armed` nine times inside the same second, and twenty-six
  // on the open before it.
  //
  // That is the whole "she talks over herself" bug, and it is why six attempts
  // at serialising the queue changed nothing: each queue WAS serialising
  // perfectly. Every drain line in his log reads `(0 waiting)` — not because
  // the queue was empty, but because there were nine queues holding one line
  // each, all speaking at once.
  //
  // `quietHoursGate` and `activationGreetingGate` are module state for exactly
  // this reason, and say so: "the hook remounts under StrictMode and on view
  // switches, and a remount must not reopen the night". The speech queue needed
  // the same treatment and did not get it.
  const speechQueue = useRef(sharedSpeechQueue);
  const speakNow = useRef({
    active: false,
    phase: "off" as string,
    sendBrief,
    /** Stop the line she is speaking, so an urgent one can take the floor. */
    interrupt: (): void => undefined,
    // `drainSpeech` needs this to open a session for a line that has nothing
    // to go out through. Defaulted to a no-op so the first render, before the
    // voice hook has published itself, cannot throw inside a drain.
    start: (): Promise<boolean> => Promise.resolve(false),
  });

  /**
   * Dispatch one unprompted line, or drop it.
   *
   * The claim is taken *before* any await, which is the whole point: the race
   * this fixes is four callbacks running to completion inside a single tick.
   */
  const speakUnprompted = useCallback(
    (
      kind: SpeechClaimant,
      brief: string,
      // Everything the queue can be told beyond "say this".
      //
      // An object rather than a tail of optional positionals, because the
      // positional form produced the same bug twice: `sequence` and then
      // `onSpoken` were each added here and dropped at a call site that stopped
      // one argument short, and both times the engine was correct and nothing
      // drove it. `speakUnprompted("reminder", brief, undefined, undefined, cb)`
      // is not a shape anybody reads accurately.
      //
      // - `freshnessMs` — discard rather than say it stale.
      // - `sequence` — position in a planned run, so the opening keeps the
      //   order he dictated out loud instead of falling to the priority sort.
      // - `onSpoken` — run only after playback finishes, which is when a
      //   reminder or deputy report may honestly be retired.
      // - `identity` — the same event offered twice is still one event.
      options: {
        freshnessMs?: number;
        sequence?: number;
        onSpoken?: () => void;
        identity?: string;
        urgent?: boolean;
      } = {},
    ): boolean => {
      const { freshnessMs, sequence, onSpoken, identity, urgent } = options;
      if (
        !claimUnsolicitedVoice({
          urgent,
          ownerPlannedSequence: sequence !== undefined,
        })
      ) {
        log(`unsolicited audio muted or rate-limited: ${kind}`);
        return false;
      }
      // Queued, not claimed. The floor this replaces dropped whatever could
      // not speak immediately, so opening the app said the greeting and
      // silently binned the rundown he wanted — and its claim expired after
      // twenty seconds whether or not she had stopped talking, which is how a
      // long opening got barged into. Both were the same complaint.
      const queued = speechQueue.current.enqueue(
        { kind, brief, freshnessMs, sequence, onSpoken, identity, urgent },
        Date.now(),
      );
      drainSpeech.current();
      // False when it was folded into one already waiting — collapsed, or the
      // same identity offered again. The callers that log a line only when it
      // was genuinely taken read this.
      return queued;
    },
    [log],
  );

  /**
   * Release the next queued line, if she is not already saying one.
   *
   * A ref rather than a callback so the socket's own handlers — which outlive
   * any render — can drive it without going stale.
   */
  /**
   * The microphone toggle, reachable from the long-lived event listeners.
   *
   * A ref for the same reason `drainSpeech` is one: those listeners are set up
   * once and outlive every render, so capturing the callback directly would
   * pin the first render's binding — and adding it to the dependency array
   * would tear the listeners down and rebuild them on every render instead.
   */
  const voiceCapture = useRef({
    engaged: (): boolean => false,
    start: (): void => undefined,
    stop: (): void => undefined,
  });
  /** When the drain last tried to open a session for an unprompted line. */
  const unpromptedStartAttemptAt = useRef<number | null>(null);
  const drainSpeech = useRef<() => void>(() => undefined);
  useEffect(() => {
    drainSpeech.current = () => {
      const urgentWaiting = speechQueue.current.wantsToCutIn();
      const holdDelay = proactiveSpeechDelay(
        Date.now(),
        ownerConversationHoldUntil.current,
        urgentWaiting,
      );
      if (holdDelay > 0) {
        if (proactiveRetryTimer.current === undefined) {
          proactiveRetryTimer.current = window.setTimeout(() => {
            proactiveRetryTimer.current = undefined;
            drainSpeech.current();
          }, holdDelay);
        }
        return;
      }
      if (proactiveRetryTimer.current !== undefined) {
        window.clearTimeout(proactiveRetryTimer.current);
        proactiveRetryTimer.current = undefined;
      }
      // She is already talking. Hold, do not dispatch.
      //
      // The queue cannot see this by itself. Its `inFlight` is set in exactly
      // one place — `next()` — so it knows only about lines IT handed out. A
      // turn Connor started never goes through the queue at all, so while she
      // is mid-answer the queue believes it is idle, and `speakUnprompted`
      // drains synchronously the moment anything is enqueued.
      //
      // What that produced: a care nudge, a work notice or a "you're back"
      // firing a second `response.create` into a live realtime response while
      // she was mid-sentence — her talking over herself, which is the single
      // fastest way to get a proactive assistant muted. `deliverNudge` used to
      // stop it by DROPPING the line, and dropping was the wrong remedy
      // (the Rust side had already marked the occasion spent, so a dropped
      // nudge was never re-offered). Holding is the right one: the line keeps
      // its place and its freshness limit, and the next drain says it.
      //
      // Drains are not rare — every enqueue triggers one, and the voice phase
      // effect below re-runs on every phase change — so a held line is picked
      // up as soon as she stops.
      // She is mid-sentence — hold, unless what is waiting cannot wait.
      //
      // Holding is right for almost everything (see the note above). The one
      // exception is the thing the owner asked for by name: something that
      // changes where he is heading is worth less the longer it queues behind a
      // remark about the news, and by the time her sentence ends he has moved
      // on. `wantsToCutIn` is true only when SHE marked a line urgent through
      // `eevee.owner.interject`; nothing infers it from a kind.
      if (speakNow.current.phase === "speaking") {
        if (!urgentWaiting) return;
        // Stop the audio and free the slot, then fall through and say the
        // urgent line now rather than on the next drain.
        pendingSpokenAcknowledgement.current = undefined;
        speakNow.current.interrupt();
        speechQueue.current.finished();
      }
      const next = speechQueue.current.next(Date.now());
      if (!next) return;
      // No speaker session is up, so open the speaker-only Claude path and let
      // the phase change drain it.
      //
      // Without this, everything above is machinery for a sentence that is
      // never said. `sendBrief` needs a live Claude speaker session; with the app open
      // and the microphone closed — most of the day — it returned false, the
      // line went back on the queue, and it sat there until he happened to
      // summon her, by which time its freshness limit had usually expired it.
      // The runtime noticed, decided, claimed the occasion and produced the
      // words; this was where they stopped.
      //
      // This start is intentionally not a conversation start. It calls
      // `connect(false)`, so a volunteered line can be heard without selecting
      // the Mac's default input or waking a Continuity microphone.
      if (!speakNow.current.active) {
        speechQueue.current.finished();
        speechQueue.current.enqueue(next, Date.now());
        // Backed off, not hammered. See `shouldAttemptUnpromptedStart` — this
        // exact call, unguarded, was the 235-attempts-a-second storm.
        const now = Date.now();
        if (shouldAttemptUnpromptedStart(now, unpromptedStartAttemptAt.current)) {
          unpromptedStartAttemptAt.current = now;
          void speakNow.current.start();
        }
        return;
      }
      const now = Date.now();
      if (
        repairSpeechBlockedByQuietHours(
          next.identity,
          quietHoursGate.mayInterrupt(new Date(now)),
        )
      ) {
        // Rust still owns delivery. Remove this in-memory offer without running
        // `onSpoken`; the durable cursor remains pending and the quiet-aware
        // repair tick will offer the latest generation again after quiet hours.
        speechQueue.current.finished();
        log(`repair status held for quiet hours: ${next.identity}`);
        return;
      }
      if (!speakNow.current.sendBrief(next.brief)) {
        // Nothing to say it. Put it back rather than losing it: the socket
        // reconnecting is a pause, not a reason he never hears this.
        //
        // `next` carries its original `queuedAt`, so this does not reset its
        // age — a line whose moment has passed still expires on the next drain
        // rather than surviving indefinitely on a socket that keeps failing.
        speechQueue.current.finished();
        speechQueue.current.enqueue(next, Date.now());
        return;
      }
      pendingSpokenAcknowledgement.current = next.onSpoken;
      log(`speaking ${next.kind} (${speechQueue.current.waiting()} waiting)`);
    };
  });
  useEffect(() => {
    const engaged = () => Boolean(
      realtimeSession.current?.isVoiceCaptureEngaged()
      || realtimeVoice.phase === "connecting"
      || realtimeVoice.active
    );
    voiceCapture.current = {
      engaged,
      start: () => {
        if (!engaged()) void toggleVoiceCapture();
      },
      stop: () => {
        void stopVoiceCapture("voice listening stopped by UI action");
      },
    };
  });
  useEffect(() => {
    const selected = selectBriefVoiceSurface(
      realtimeSession.current,
      realtime.phase,
      {
        active: realtimeVoice.active,
        phase: realtimeVoice.phase,
        sendBrief,
        interruptSpeech: realtimeVoice.interruptSpeech,
      },
    );
    speakNow.current = {
      active: selected.active,
      phase: selected.phase,
      // Resolve at call time as well as render time. A diagnostics state update
      // schedules a render; the gateway can become usable in the sliver before
      // React commits it, and that must not send the same line to the fallback.
      sendBrief: (brief) => selectBriefVoiceSurface(
        realtimeSession.current,
        realtime.phase,
        {
          active: realtimeVoice.active,
          phase: realtimeVoice.phase,
          sendBrief,
          interruptSpeech: realtimeVoice.interruptSpeech,
        },
      ).sendBrief(brief),
      interrupt: () => selectBriefVoiceSurface(
        realtimeSession.current,
        realtime.phase,
        {
          active: realtimeVoice.active,
          phase: realtimeVoice.phase,
          sendBrief,
          interruptSpeech: realtimeVoice.interruptSpeech,
        },
      ).interrupt(),
      start: async () => {
        const session = realtimeSession.current;
        // Proactive speech gets a speaker, never a surprise microphone. The
        // realtime fallback opens an input device, which on this Mac can wake
        // the iPhone Continuity microphone. If the speaker-only Claude path is
        // unavailable, the line stays queued until he deliberately summons
        // Eevee; it does not turn his phone into an accessory behind his back.
        return coordinateProactiveSpeech(session, log);
      },
    };
    // The other half of the hold above. A line held because she was mid-answer
    // has nothing else to wake it: the enqueue that would have drained it has
    // already happened. This effect runs on every phase change, so the moment
    // she stops speaking the queue is drained again.
    if (selected.phase !== "speaking") drainSpeech.current();
  });
  useEffect(() => {
    greetOnSummon.current = () => {
      const now = Date.now();
      if (!quietHoursGate.mayInterrupt(new Date(now))) return;
      const includeGreeting = quietAwareActivationGreetingGate.shouldGreet(now);
      if (includeGreeting) quietAwareActivationGreetingGate.markGreeted(now);
      void greetWithBrief(now, includeGreeting);
    };
    const greetWithBrief = async (now: number, includeGreeting: boolean) => {
      // The day's facts, raced against a short deadline. The first call can
      // sit behind the one-time calendar permission prompt for thirty
      // seconds, and a greeting that waits thirty seconds is not a greeting —
      // so the race loses gracefully: he is greeted without a schedule, the
      // prompt stays up for him, and tomorrow the beat is there. The fetch is
      // NOT cancelled on timeout, deliberately, for exactly that reason.
      const briefFacts = await Promise.race([
        invoke<{
          schedule?: ScheduleBlock[];
          carried?: string[];
          plan?: string;
          overnight?: OvernightJob[];
          monitors?: MonitoredProperty[];
        }>("opening_brief_facts")
          .catch(() => null),
        new Promise<null>((resolve) => setTimeout(() => resolve(null), 1_500)),
      ]);

      // One composed opening, in his order, rather than four speakers racing.
      //
      // > "just tell me one voiceline at a time. 'Hey Boss, (add a little
      // > greeting)' 'Here's your rundown for what happened overnight' then
      // > she tells me what she took care of and make suggestions for the day."
      //
      // Before this there was no opening — the greeting, the return notice,
      // the night summary and the care nudge each fired on their own timer and
      // whichever won spoke while the rest were binned. What he heard changed
      // every launch, which is why he kept having to report it.
      const state = snapshotRef.current;
      const receipt = readOpeningReceipt();
      const fullBrief = shouldDeliverFullBrief(now, receipt);
      const firstFullBriefToday = receipt.fullBriefDay !== localDayKey(now);
      const allMonitors = [
        ...(briefFacts?.monitors ?? []),
        ...monitoredUpdates(state),
      ];
      const monitors = changedOpeningMonitors(
        allMonitors,
        receipt,
        fullBrief && firstFullBriefToday,
      );
      const allOvernight = briefFacts?.overnight ?? [];
      const overnight = unseenOpeningJobs(allOvernight, receipt);
      const allPressing = pressingStories(latestNews.current?.() ?? [], now)
        .map((story) => `${story.title} (${story.source})`);
      const pressing = unseenPressingStories(allPressing, receipt);
      const opening = buildOpening({
        schedule: fullBrief ? (briefFacts?.schedule ?? []) : [],
        carried: fullBrief ? (briefFacts?.carried ?? []) : [],
        plan: fullBrief ? briefFacts?.plan : undefined,
        // What her deputies settled while he was gone. Empty on a quiet night,
        // and the beat is then skipped like every other one with nothing
        // behind it.
        overnight,
        // How he asked to be addressed, in his own words: "Hey Boss".
        address: "Boss",
        hour: new Date(now).getHours(),
        // The things he watches, and only the ones that moved.
        //
        // One entry today, because the YouTube channel is the only property he
        // has actually asked her to monitor that reports anything. He named the
        // others as future: "the shopify app (applicable in the future) ... and
        // any other thing I have that I need her to monitor". Adding one is a
        // line here, not a change to `buildOpening`.
        // The runtime's monitors first, then the UI's own. RankForge comes
        // from its scheduler's state file on the Rust side; the YouTube number
        // comes from the analytics snapshot this hook already holds. Both are
        // "things he watches that moved", and neither invents a line when its
        // source has nothing to say.
        monitors,
        // Almost always empty, and deliberately so. See `pressingNews`: recent,
        // American, and either corroborated by a second outlet or naming
        // something with consequences. Everything else waits until he opens the
        // news himself.
        pressing,
      });
      // A reload after the greeting may still owe him later beats. The
      // persisted greeting cooldown suppresses only that greeting, not the
      // unacknowledged facts that followed it.
      const beats = includeGreeting
        ? opening
        : opening.filter((beat) => beat.openingReceiptPart !== "greeting");
      const finalFullBriefSequence = fullBrief && beats.length > 0
        ? Math.max(...beats.map((beat) => beat.sequence ?? 0))
        : null;
      // The sequence goes with it — see `speakUnprompted`. Without it the
      // queue sorts these by priority and he hears them out of his order.
      for (const beat of beats) {
        const acknowledgements: Array<() => void> = [];
        if (beat.openingReceiptPart === "monitors") {
          acknowledgements.push(() => acknowledgeOpeningMonitors(monitors));
        } else if (beat.openingReceiptPart === "overnight") {
          acknowledgements.push(() => acknowledgeOpeningJobs(overnight));
        } else if (beat.openingReceiptPart === "pressing") {
          acknowledgements.push(() => acknowledgeOpeningStories(pressing));
        }
        if (beat.sequence === finalFullBriefSequence) {
          acknowledgements.push(() => acknowledgeFullOpeningBrief(now));
        }
        speakUnprompted(beat.kind, beat.brief, {
          freshnessMs: beat.freshnessMs,
          sequence: beat.sequence,
          identity: [
            "opening",
            localDayKey(now),
            beat.openingReceiptPart ?? beat.kind,
            beat.brief,
          ].join(":"),
          onSpoken: acknowledgements.length > 0
            ? () => acknowledgements.forEach((acknowledge) => acknowledge())
            : undefined,
        });
      }
    };
  }, [speakUnprompted]);

  const onAudioLevel = useRef(options?.onAudioLevel);
  onAudioLevel.current = options?.onAudioLevel;
  const onOwnerCommand = useRef(options?.onOwnerCommand);
  onOwnerCommand.current = options?.onOwnerCommand;
  // Held in a ref for the same reason: the session outlives any one render, and
  // a screen description captured at construction would be stale by the time a
  // prompt needed it.
  const onScreenState = useRef(options?.onScreenState);
  onScreenState.current = options?.onScreenState;
  const latestNews = useRef(options?.latestNews);
  latestNews.current = options?.latestNews;
  const onBeforeVoiceCaptureStart = useRef(options?.onBeforeVoiceCaptureStart);
  onBeforeVoiceCaptureStart.current = options?.onBeforeVoiceCaptureStart;


  const applySnapshot = useCallback((next: MissionControlSnapshot) => {
    if (!shouldApplySnapshotRevision(snapshotRevision.current, next.snapshot_revision)) {
      return false;
    }
    snapshotRevision.current = next.snapshot_revision;
    // Kept in a ref as well as in state because the summon runs inside a Tauri
    // event listener registered once, and React state read from that closure is
    // whatever it was when the listener was created. Deciding which transition
    // is legal from a stale state is how the summon drove the machine into
    // `Error` and left it there.
    visualState.current = next.application_state.state;
    setSnapshot(next);
    return true;
  }, []);

  const transitionState = useCallback(
    async (event: EeveeStateEvent, reason: string) => {
      const next = await invoke<MissionControlSnapshot>("application_state_event", { event, reason });
      applySnapshot(next);
      return next;
    },
    [applySnapshot],
  );

  const setDevelopmentState = useCallback(
    async (target: EeveeVisualState) => {
      if (!import.meta.env.DEV) throw new Error("development state controls are disabled");
      const next = await invoke<MissionControlSnapshot>("set_development_application_state", { target });
      applySnapshot(next);
      return next;
    },
    [applySnapshot],
  );

  const refresh = useCallback(async () => {
    try {
      const next = await invoke<MissionControlSnapshot>("mission_control_snapshot");
      applySnapshot(next);
      setRuntimeError(null);
      return next;
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setRuntimeError(message);
      log(`snapshot failed: ${message}`);
      throw error;
    }
  }, [applySnapshot, log]);

  useEffect(() => {
    // Exactly one mount runs any of this.
    //
    // Everything below owns the microphone controller and registers the Rust
    // event listeners. Run by nine mounts — which his log shows happening,
    // nine `wake word armed` inside one second — that is nine capture owners,
    // nine voices, and every event handled nine times.
    //
    // The claim is released in the teardown, so React's mount/unmount/mount
    // cycle hands ownership to the survivor rather than deadlocking on a
    // claim nobody holds.
    const claim = Symbol("eevee-runtime");
    if (runtimeOwner !== null) {
      log("runtime already owned by another mount; this one stands down");
      return;
    }
    runtimeOwner = claim;

    let disposed = false;
    let unlistenSnapshot: (() => void) | undefined;
    let unlistenAction: (() => void) | undefined;
    let unlistenNudge: (() => void) | undefined;
    let unlistenReturn: (() => void) | undefined;
    let unlistenWork: (() => void) | undefined;
    let unlistenScreenFollowup: (() => void) | undefined;
    let unlistenRepair: (() => void) | undefined;
    let unlistenInterject: (() => void) | undefined;
    let unlistenReminder: (() => void) | undefined;
    let unlistenWake: (() => void) | undefined;
    let unlistenDeputy: (() => void) | undefined;
    let unlistenEventLead: (() => void) | undefined;

    const start = async () => {
      if (!window.__TAURI__) {
        setRuntimeError("TAURI BRIDGE OFFLINE");
        // DEV harness: reviewing the surfaces in a plain browser means the
        // bridge is legitimately absent, and a permanent fault banner would
        // make every healthy state unreviewable. This lets the harness clear
        // the bridge error it just caused — nothing else can, and it is
        // deleted on unmount, so it can never ship.
        if (import.meta.env.DEV) {
          window.__EEVEE_DEV__ = {
            ...window.__EEVEE_DEV__,
            clearRuntimeError: () => setRuntimeError(null),
          } as NonNullable<Window["__EEVEE_DEV__"]>;
        }
        return;
      }
      try {
        const first = await invoke<MissionControlSnapshot>("mission_control_snapshot");
        if (disposed) return;
        applySnapshot(first);
        realtimeSession.current = new ClaudeVoiceSession({
          invoke,
          // Night watch: text-only replies inside the quiet window unless
          // the owner flipped her switch for the night. Read per speech
          // attempt, so a turn that crosses 8am speaks its next answer.
          isVoiceMuted: () => nightWatch.voiceMuted(new Date()),
          onDiagnostics: setRealtime,
          onSnapshot: applySnapshot,
          // `onDiagnostics` already carries the fallback as `realtime.error`.
          // It is a voice-path fault, not proof that Mission Control is down.
          onFallback: () => undefined,
          onConversationComplete: () => {
            setRecording(false);
            void transitionState(
              "listening_stopped",
              // Fires when the follow-up window elapses, not when the reply
              // ends: the microphone now stays live across a turn boundary so
              // the owner can simply keep talking.
              "Follow-up window elapsed and microphone disarmed",
            ).catch(() => undefined);
          },
          onRuntimeBriefComplete: (delivered) => {
            if (disposed) return;
            const acknowledge = pendingSpokenAcknowledgement.current;
            pendingSpokenAcknowledgement.current = undefined;
            if (delivered) acknowledge?.();
            speechFloor.current.release();
            speechQueue.current.finished();
            drainSpeech.current();
          },
          onAudioLevel: (level) => onAudioLevel.current?.(level),
          onAssistantDelta: setStreamingReply,
          onComposing: setComposing,
          onOwnerCommand: (text) => onOwnerCommand.current?.(text) === true,
          onOwnerActivity: () => {
            ownerConversationHoldUntil.current =
              Date.now() + OWNER_CONVERSATION_QUIET_MS;
          },
          onScreenState: () => onScreenState.current?.() ?? null,
        });
        unlistenSnapshot = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<MissionControlSnapshot>(
            "mission-control://updated",
            (event: TauriEvent<MissionControlSnapshot>) => {
              if (disposed) return;
              applySnapshot(event.payload);
            },
          ),
          () => disposed,
        );
        if (disposed) return;
        unlistenInterject = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<{ message?: string; why?: string }>(
            EEVEE_INTERJECT_EVENT,
            (event) => {
              if (disposed) return;
              const message = (event.payload?.message ?? "").trim();
              if (message === "") return;
              // Her words, spoken as she wrote them — not a brief for the model
              // to render. An interjection that has to make a round trip to be
              // phrased is not an interruption, and she has already decided
              // both what to say and that it will not keep.
              //
              // No freshness limit: `urgent` means it takes the floor now, so
              // it never sits long enough to go stale, and expiring the one
              // line that was worth cutting in for would be the worst possible
              // thing to drop.
              if (
                speakUnprompted("interjection", message, {
                  urgent: true,
                  identity: `interject-${message}`,
                })
              ) {
                log(`interjected (${event.payload?.why ?? "no reason given"}): ${message}`);
              }
            },
          ),
          () => disposed,
        );
        if (disposed) return;
        unlistenScreenFollowup = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<string>(EEVEE_SCREEN_FOLLOWUP_EVENT, (event) => {
            if (disposed) return;
            const delivery = screenFollowupDelivery(event.payload);
            if (!delivery) {
              log("screen follow-up ignored: invalid event payload");
              return;
            }
            if (speakUnprompted("screen-followup", delivery.brief, {
              freshnessMs: SCREEN_FOLLOWUP_FRESHNESS_MS,
              identity: delivery.identity,
            })) {
              log(`screen follow-up queued: ${delivery.identity}`);
            }
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenWork = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<string>(EEVEE_WORK_NOTICE_EVENT, (event) => {
            if (disposed) return;
            const voice = speakNow.current;
            // Through the same delivery as every other unprompted line: dropped
            // rather than queued if she cannot say it well right now, because a
            // remark about a build that broke twenty minutes ago is history.
            const delivery = deliverNudge(event.payload, {
              // She can be heard whenever the app is up: her voice is rendered by
              // ElevenLabs, and `drainSpeech` opens a session when there is not
              // one. Gating this on a live microphone dropped the line and,
              // worse, dropped an occasion the Rust side had already spent.
              voiceOpen: true,
              busy: voice.phase === "speaking",
            });
            if (delivery.kind !== "speak") {
              log(`work noticed (${delivery.reason}, not spoken): ${event.payload}`);
              return;
            }
            // Bounded, against the comment three lines up that says a remark
            // about a build that broke twenty minutes ago is history. It was
            // enqueued with no limit at all, so a backed-up queue said it
            // whenever it cleared.
            if (
              !speakUnprompted("work-noticed", delivery.brief, {
                freshnessMs: WORK_NOTICED_FRESHNESS_MS,
              })
            ) {
              return;
            }
            log(`work noticed: ${event.payload}`);
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenRepair = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<RepairStatusEvent>(
            EEVEE_REPAIR_STATUS_EVENT,
            (event) => {
              if (disposed) return;
              const delivery = repairStatusDelivery(event.payload);
              if (!delivery) {
                log("repair status ignored: invalid event payload");
                return;
              }
              const { acknowledgement, brief, identity } = delivery;
              if (!speakUnprompted("deputy", brief, {
                identity,
                onSpoken: () => {
                  // Speech completion is not durable delivery. Retain this
                  // exact generation while the existing backed-off retrier
                  // commits the Rust cursor; a later generation has a distinct
                  // identity and remains free to speak immediately.
                  sharedSpeechQueue.retainIdentity(identity);
                  log(
                    `repair status spoken: ${event.payload.repair_id} generation ${event.payload.generation}`,
                  );
                  sharedDeputyAcknowledgementRetrier.acknowledge(
                    identity,
                    () => invoke(acknowledgement.command, acknowledgement.args),
                    (attempt, retryInMs) => {
                      log(
                        `repair acknowledgement ${event.payload.repair_id} generation ${event.payload.generation} failed (attempt ${attempt}); retrying in ${retryInMs}ms`,
                      );
                    },
                    () => {
                      sharedSpeechQueue.releaseIdentity(identity);
                      log(
                        `repair acknowledgement saved: ${event.payload.repair_id} generation ${event.payload.generation}`,
                      );
                    },
                  );
                },
              })) {
                log(
                  `repair status already queued: ${event.payload.repair_id} generation ${event.payload.generation}`,
                );
              }
            },
          ),
          () => disposed,
        );
        if (disposed) return;
        unlistenReturn = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<string>(EEVEE_RETURN_EVENT, (event) => {
            if (disposed) return;
            // Coming back is engagement — the same deliberate act as a summon,
            // and the thing `quiet_phase` waits for before it will allow any
            // unprompted line at all.
            void invoke("note_owner_present").catch(() => undefined);
            const voice = speakNow.current;
            const delivery = deliverNudge(
              `He has just come back to the machine after ${event.payload} away.`,
              { // She can be heard whenever the app is up: her voice is rendered by
              // ElevenLabs, and `drainSpeech` opens a session when there is not
              // one. Gating this on a live microphone dropped the line and,
              // worse, dropped an occasion the Rust side had already spent.
              voiceOpen: true, busy: voice.phase === "speaking" },
            );
            if (delivery.kind !== "speak") {
              log(`owner returned (${event.payload}); not spoken: ${delivery.reason}`);
              return;
            }
            // The runtime already refuses to greet him for a return he made
            // twenty minutes ago — `ReturnThresholds::notice_window_ms` is two
            // minutes, and its comment says that greeting one late "would read
            // as Eevee being confused rather than attentive". That guarantee
            // ended at the emit: the queue was handed no limit, so a greeting
            // that landed mid-sentence waited and was then said several minutes
            // after his hands were already back on the keyboard.
            if (
              !speakUnprompted("owner-returned", delivery.brief, {
                freshnessMs: RETURN_GREETING_FRESHNESS_MS,
              })
            ) {
              return;
            }
            log(`owner returned after ${event.payload}`);
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenNudge = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<string>(EEVEE_CARE_NUDGE_EVENT, (event) => {
            if (disposed) return;
            // She is present, so she can simply say it into the conversation
            // that is already open. Routing this through narrateBriefing would
            // stop the realtime socket and kill whatever exchange it landed in
            // the middle of.
            const voice = speakNow.current;
            const delivery = deliverNudge(event.payload, {
              // She can be heard whenever the app is up: her voice is rendered by
              // ElevenLabs, and `drainSpeech` opens a session when there is not
              // one. Gating this on a live microphone dropped the line and,
              // worse, dropped an occasion the Rust side had already spent.
              voiceOpen: true,
              busy: voice.phase === "speaking",
            });
            if (delivery.kind !== "speak") {
              log(`care nudge dropped (${delivery.reason}): ${event.payload}`);
              return;
            }
            // Queued with a freshness limit rather than dropped when she is
            // mid-sentence. The Rust side marks the occasion spent when it
            // evaluates it, so a nudge dropped here was never re-offered — the
            // observation was made, recorded as delivered, and never said.
            speakUnprompted("care-nudge", delivery.brief, {
              freshnessMs: NUDGE_FRESHNESS_MS,
            });
            log(`care nudge: ${event.payload}`);
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenReminder = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<{
            reminder_id: string;
            text: string;
            stale: boolean;
          }>(EEVEE_REMINDER_EVENT, (event) => {
            if (disposed) return;
            const { reminder_id: id, text, stale } = event.payload;
            // Said as what it is. A reminder that comes hours late and is
            // announced as if it were on time is worse than useless — he acts
            // on it. The runtime decides what counts as late; this only
            // carries the fact through.
            const brief = stale
              ? `He asked to be reminded, and this is overdue: ${text}. Say so — it was due a while ago.`
              : `He asked to be reminded: ${text}`;
            // Retired when it is SPOKEN, not when it is queued.
            //
            // This used to acknowledge immediately after `speakUnprompted`,
            // with a comment saying "only now is it retired — after it has
            // actually been spoken". That was true of the dropping floor, which
            // returned false when it could not speak. It stopped being true the
            // moment the queue replaced it: the queue accepts everything and
            // always returns true, so the guard below became dead code and the
            // reminder was marked delivered while still sitting in a JS array
            // behind whatever Eevee was mid-sentence on.
            //
            // `Reminder::due()` requires `outstanding()`, so a reminder retired
            // that way and then lost to a window reload never comes back —
            // exactly the failure the Rust tick's own comment says cannot
            // happen.
            //
            // Keyed on the reminder id, because the tick re-offers the SAME
            // reminder every sixty seconds until it is acknowledged — by
            // design, so one lost to a reload comes back — and acknowledgement
            // now waits for speech. Without the key, a reminder waiting behind
            // the opening rundown accumulated one copy per minute and he heard
            // it once per minute of backlog.
            speakUnprompted("reminder", brief, {
              identity: `reminder:${id}`,
              onSpoken: () => {
                log(`reminder: ${text}`);
                void invoke("acknowledge_reminder", { reminderId: id }).catch(
                  () => undefined,
                );
              },
            });
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenEventLead = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<{
            event_id: string;
            title: string;
            starts_at_unix_ms: number;
            minutes_until: number;
            location: string | null;
          }>(EEVEE_EVENT_LEAD_EVENT, (event) => {
            if (disposed) return;
            const { event_id: id, title, starts_at_unix_ms: startsAt, minutes_until: minutes, location } = event.payload;
            // His clock, kept out loud: "your 2:45 is in ten minutes." The
            // facts go to the model, the sentence stays hers. Nothing is
            // acknowledged — the Rust tick offers each event once per start
            // time, and the identity below collapses the re-offer that
            // arrives if this one is still queued behind a longer line.
            const at = new Date(startsAt);
            const clock = `${at.getHours()}:${String(at.getMinutes()).padStart(2, "0")}`;
            const where = location ? ` at ${location}` : "";
            const brief =
              `On his calendar: ${title}${where} at ${clock}, about ${minutes} `
              + `${minutes === 1 ? "minute" : "minutes"} from now. Give him the lead time.`;
            speakUnprompted("reminder", brief, {
              identity: `event-lead:${id}:${startsAt}`,
              onSpoken: () => log(`event lead: ${title} in ${minutes}m`),
            });
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenDeputy = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<DeputySpeechEvent | string>(EEVEE_DEPUTY_EVENT, (event) => {
            if (disposed) return;
            // The point of background work: he hears the answer without having
            // asked again. A finished job nobody mentioned is the same as one
            // that never ran.
            //
            // Shipped Rust (through f884410) emits the brief as a BARE STRING;
            // the object shape is newer than any installed binary. Tolerate
            // both, or a replayed deputy report feeds `undefined` into
            // `sendBrief`, which throws inside the speech-drain effect and —
            // with no error boundary above it — unmounted the entire app
            // (three installed builds, one white window each; diagnosed
            // 2026-08-07 from ui.log + the bundle's own sourcemap).
            const payload: DeputySpeechEvent =
              typeof event.payload === "string"
                ? { kind: "finished", job_id: null, brief: event.payload }
                : event.payload;
            const acknowledgement = deputyReportAcknowledgementCommand(payload);
            const speechIdentity = deputySpeechIdentity(payload);
            if (!speakUnprompted("deputy", payload.brief, {
              identity: speechIdentity,
              onSpoken: acknowledgement
                ? () => {
                    const jobId = acknowledgement.args.jobId;
                    const identity = speechIdentity ?? `deputy:${jobId}`;
                    const retryIdentity = identity.startsWith("repair:")
                      ? identity
                      : jobId;
                    // Playback is finished, but delivery is not durable until
                    // Rust saves `reported=true`. Keep this exact identity
                    // deduplicated while an independent, backed-off loop
                    // retries the acknowledgement; later ordinary job ids and
                    // repair generations remain free to speak.
                    sharedSpeechQueue.retainIdentity(identity);
                    log(`deputy reported: ${jobId}`);
                    sharedDeputyAcknowledgementRetrier.acknowledge(
                      retryIdentity,
                      () => invoke(acknowledgement.command, acknowledgement.args),
                      (attempt, retryInMs) => {
                        // Never include the report/outcome or the invoke error
                        // here. This log proves retry liveness without copying
                        // potentially sensitive worker output.
                        log(
                          `deputy acknowledgement ${jobId} failed (attempt ${attempt}); retrying in ${retryInMs}ms`,
                        );
                      },
                      () => {
                        sharedSpeechQueue.releaseIdentity(identity);
                        log(`deputy acknowledgement saved: ${jobId}`);
                      },
                    );
                  }
                : undefined,
            })) {
              log(`deputy result held (floor busy)`);
              return;
            }
            if (!acknowledgement) log(`deputy update queued`);
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenWake = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<{
            phrase: string;
            responds_unprompted: boolean;
            score: number;
            preroll_pcm?: string;
            preroll_ms?: number;
            preroll_rate?: number;
          }>(EEVEE_WAKE_EVENT, (event) => {
            if (disposed) return;
            const { phrase, responds_unprompted: unprompted } = event.payload;
            // Stashed before the socket is asked for, because the session
            // drains it the moment it opens — see `takePreroll`.
            pendingPreroll.current = event.payload.preroll_pcm
              ? {
                  pcm: event.payload.preroll_pcm,
                  // `preroll_rate` has been emitted by the helper, parsed by
                  // `wake_sidecar.rs` and forwarded in this payload since it
                  // was written, and read by nothing. Now the append site
                  // checks it.
                  rate: event.payload.preroll_rate ?? 0,
                }
              : null;
            log(`wake: ${phrase} (${event.payload.score.toFixed(2)})`);

            // Being spoken to at all is the deliberate act that ends the
            // overnight hold, exactly as the shortcut is — he addressed her.
            quietHoursGate.markOpened(Date.now());
            void invoke("note_owner_present").catch(() => undefined);

            // The bare word arms the microphone without answering. Whether she
            // says anything is decided by the first thing he actually says —
            // see `onOwnerText` and `classify_wake_intent`.
            pendingWakeIntent.current = !unprompted;
            unpromptedWakePending.current = unprompted;

            void (async () => {
              // Transfer ownership before awaiting anything. A second wake can
              // arrive while the microphone is opening; clearing the ref after
              // that wait would erase the newer wake, while leaving this one
              // in the ref could replay it into an unrelated later session.
              const wakePreroll = pendingPreroll.current;
              pendingPreroll.current = null;
              const session = realtimeSession.current;
              onBeforeVoiceCaptureStart.current?.();
              const taken = await coordinateVoiceOpening({
                cascade: async () => {
                  if (!session) return false;
                  const opened = await openPreparedCascadeVoice(
                    session,
                    () => realtimeStopper.current(),
                  );
                  if (opened && wakePreroll) {
                    session.seedPreroll?.(wakePreroll.pcm, wakePreroll.rate);
                  }
                  return opened;
                },
                stopSocket: () => realtimeStopper.current(),
                log,
              });
              if (taken === null) return;
              setRecording(true);
              setRuntimeError(null);
              // The same transitions the shortcut and the mic button make.
              // Without them the state machine keeps its pre-wake value, so
              // being woken at the sleep screen left the orb asleep for the
              // whole conversation — the one entry point he did not
              // deliberately trigger was also the only one that did not say
              // so. Idempotent: if she is already up, she is up.
              for (const event of summonTransitions(visualState.current)) {
                await transitionState(event, "woken by name").catch(
                  (error: unknown) => {
                    if (!isAlreadyListening(error)) throw error;
                  },
                );
              }
            })();
          }),
          () => disposed,
        );
        if (disposed) return;
        unlistenAction = await retainListenerUnlessDisposed(
          window.__TAURI__.event.listen<string>("eevee://ui-action", (event) => {
            if (disposed) return;
            // Muting is handled here as well as by the instant intent ladder.
            //
            // This listener used to drop every payload that was not the
            // activation event, so `mute_voice` and `unmute_voice` — emitted by
            // `EeveeAppAction::MuteVoice` — were discarded in silence. The
            // vocabulary was dead at both ends: nothing reachable emitted it and
            // nothing here would have heard it.
            if (event.payload === "retry_microphone") {
              // A background health tick is not the owner's consent to open an
              // input device. On Macs with Continuity Camera enabled, asking
              // for the default input can wake the iPhone microphone even when
              // nobody is trying to speak to Eevee. Keep the detector off;
              // Option+Space and the on-screen microphone remain deliberate
              // ways to begin a voice turn.
              log("automatic microphone retry suppressed; wake word remains off");
              return;
            }
            if (
              applyVoiceCaptureUiAction(
                event.payload,
                voiceCapture.current.engaged(),
                voiceCapture.current,
              )
            ) {
              log(`ui-action ${event.payload}`);
              return;
            }
            if (event.payload !== EEVEE_ACTIVATE_VOICE_EVENT) return;
            // The shortcut is the owner's own hand: it is the deliberate act
            // that ends the overnight hold (C-D8). Stamped before activation
            // so the greeting gate below reads the phase he just changed.
            quietHoursGate.markOpened(Date.now());
            // The same deliberate act, told to the half of the system that
            // decides whether to ever speak first. Without it `quiet_phase`
            // stays `Holding` and every unprompted line is withheld forever.
            void invoke("note_owner_present").catch(() => undefined);
            void (async () => {
              try {
                const session = realtimeSession.current;
                // A bare connect, not `activateRealtimeFromShortcut`. That
                // helper greets through `beginGreetingTurn` — the one-line
                // presence greeting — and marks the shared gate doing it, so
                // the composed opening below (greeting, monitors, the day
                // walked, anything pressing) never fired on the one door he
                // actually uses. One greeting machinery, every door: the
                // opening he dictated.
                onBeforeVoiceCaptureStart.current?.();
                const taken = await coordinateVoiceOpening({
                  cascade: async () => {
                    if (!session) return false;
                    return openPreparedCascadeVoice(session, () => realtimeStopper.current());
                  },
                  stopSocket: () => realtimeStopper.current(),
                  log,
                });
                if (taken === null) throw new Error("Neither voice path could open.");
                setRecording(true);
                setRuntimeError(null);
                // Summoning her while she is *already* listening is the
                // ordinary case, not an error — a live session holds the
                // microphone open, so by the time he reaches for the shortcut
                // the machine is often in `Listening` already.
                //
                // Announcing `ListeningStarted` at it then throws, and the
                // catch below used to answer that by raising `failure_raised`,
                // which drove the machine into `Error` — where the *next*
                // press failed differently and stayed failed. His log, from
                // two presses seconds apart:
                //
                //     Listening cannot handle ListeningStarted
                //     Error     cannot handle ListeningStarted
                //
                // So the shortcut looked completely dead while the hotkey, the
                // Rust handler and this listener were all working perfectly.
                // A summon is idempotent: if she is already up, she is up.
                for (const event of summonTransitions(visualState.current)) {
                  await transitionState(event, `${taken} conversation started`)
                    .catch((error) => {
                      if (!isAlreadyListening(error)) throw error;
                    });
                }
                greetOnSummon.current();
              } catch (error) {
                const message = error instanceof Error ? error.message : String(error);
                setRuntimeError(message);
                log(`global voice activation failed: ${message}`);
                await transitionState("failure_raised", "global voice activation failed").catch(() => undefined);
              }
            })();
          }),
          () => disposed,
        );
      } catch (error) {
        if (!disposed) {
          const message = error instanceof Error ? error.message : String(error);
          setRuntimeError(message);
          log(`runtime initialization failed: ${message}`);
        }
      }
    };

    // Initialize the runtime without opening an input device. The wake-word
    // helper remains deliberately inert: launching Eevee, reloading its
    // webview, and background health retries must never select the Mac's
    // default input (and thereby ping an iPhone Continuity microphone). Voice
    // still opens from an explicit Option+Space press or microphone-button
    // click, which are owner actions rather than background guesses.
    void start().catch((error: unknown) =>
      log(`runtime initialization failed: ${String(error)}`),
    );

    return () => {
      disposed = true;
      // Only the owner tears down, and only the owner releases the claim.
      if (runtimeOwner === claim) runtimeOwner = null;
      // Let go of the microphone with everything else. An always-on detector
      // that outlives the surface that armed it is a consent problem.
      void invoke("stop_wake_word").catch(() => undefined);
      safelyUnlisten(unlistenSnapshot);
      safelyUnlisten(unlistenAction);
      safelyUnlisten(unlistenNudge);
      safelyUnlisten(unlistenReturn);
      safelyUnlisten(unlistenWork);
      safelyUnlisten(unlistenScreenFollowup);
      safelyUnlisten(unlistenRepair);
      safelyUnlisten(unlistenInterject);
      safelyUnlisten(unlistenReminder);
      safelyUnlisten(unlistenEventLead);
      safelyUnlisten(unlistenWake);
      safelyUnlisten(unlistenDeputy);
      realtimeSession.current?.disconnect();
      realtimeSession.current = null;
      if (proactiveRetryTimer.current !== undefined) {
        window.clearTimeout(proactiveRetryTimer.current);
        proactiveRetryTimer.current = undefined;
      }
    };
  }, [applySnapshot, log, speakUnprompted, transitionState]);

  const submitCommand = useCallback(
    async (command: string) => {
      const text = command.trim();
      if (!text) return false;
      ownerConversationHoldUntil.current =
        Date.now() + OWNER_CONVERSATION_QUIET_MS;
      const submissionSequence = ++typedSubmissionSequence.current;
      setRuntimeError(null);
      try {
        // The cascade first, always: typed and spoken turns reach the same
        // Claude conversation with the same history behind them — and the same
        // brain. The socket is only a mouth of last resort when the gateway is
        // down but its own session happens to be up.
        const session = realtimeSession.current;
        if (session) {
          try {
            const sent = await submitRealtimeTextCommand(session, text, async () => {
              setRecording(false);
              await transitionState(
                "listening_stopped",
                "Typed command superseded active voice capture",
              );
            });
            if (sent) return true;
          } catch (error) {
            log(`cascade typed turn failed, trying realtime: ${String(error)}`);
          }
        }
        if (realtimeVoice.active && realtimeVoice.sendText(text)) return true;
        throw new Error("Eevee could not send the typed command on any path.");
      } catch (error) {
        if (typedSubmissionSequence.current === submissionSequence) {
          const message = error instanceof Error ? error.message : String(error);
          setRuntimeError(message);
          log(`command failed: ${message}`);
        }
        return false;
      }
    },
    [log, transitionState, realtimeVoice],
  );

  const approve = useCallback(
    async (approvalId: string) => {
      try {
        applySnapshot(await invoke<MissionControlSnapshot>("approve_kernel_request", { approvalId }));
      } catch (error) {
        setRuntimeError(String(error));
      }
    },
    [applySnapshot],
  );

  const deny = useCallback(
    async (approvalId: string) => {
      try {
        applySnapshot(await invoke<MissionControlSnapshot>("deny_kernel_request", { approvalId }));
      } catch (error) {
        setRuntimeError(String(error));
      }
    },
    [applySnapshot],
  );

  const mutateGoalExecution = useCallback(
    async (
      action: GoalExecutionAction,
      goalId: string,
      expectedRevision: number,
    ) => {
      const request = goalExecutionCommand(action, goalId, expectedRevision);
      try {
        const next = await invoke<MissionControlSnapshot>(request.command, request.args);
        applySnapshot(next);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        log(`${action} goal failed: ${message}`);
        throw error;
      }
    },
    [applySnapshot, log],
  );

  const cancelGoalExecution = useCallback(
    (goalId: string, expectedRevision: number) =>
      mutateGoalExecution("cancel", goalId, expectedRevision),
    [mutateGoalExecution],
  );

  const pauseGoalExecution = useCallback(
    (goalId: string, expectedRevision: number) =>
      mutateGoalExecution("pause", goalId, expectedRevision),
    [mutateGoalExecution],
  );

  const reprioritizeGoalExecution = useCallback(async (
    goalId: string,
    priority: TaskPriority,
    expectedRevision: number,
  ) => {
    const request = reprioritizeGoalCommand(goalId, priority, expectedRevision);
    const next = await invoke<MissionControlSnapshot>(request.command, request.args);
    applySnapshot(next);
  }, [applySnapshot]);

  const mutateAllGoalExecution = useCallback(async (
    action: "pause" | "resume",
    expectedRevision: number,
  ) => {
    const request = allGoalExecutionCommand(action, expectedRevision);
    const next = await invoke<MissionControlSnapshot>(request.command, request.args);
    applySnapshot(next);
  }, [applySnapshot]);

  const resumeGoalExecution = useCallback(
    (goalId: string, expectedRevision: number) =>
      mutateGoalExecution("resume", goalId, expectedRevision),
    [mutateGoalExecution],
  );

  const startRuntimeInspectionGoal = useCallback(async () => {
    const request = runtimeInspectionGoalCommand();
    try {
      const next = await invoke<MissionControlSnapshot>(request.command, request.args);
      applySnapshot(next);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      log(`start runtime inspection goal failed: ${message}`);
      throw error;
    }
  }, [applySnapshot, log]);

  const startPlannedGoal = useCallback(async (objective: string) => {
    const ownerRequest = objective.trim();
    const request = plannedGoalCommand(ownerRequest, ownerRequest);
    try {
      const next = await invoke<MissionControlSnapshot>(request.command, request.args);
      applySnapshot(next);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      log(`start planned goal failed: ${message}`);
      throw error;
    }
  }, [applySnapshot, log]);

  const startRuntimeInspectionAgent = useCallback(async () => {
    const request = runtimeInspectionAgentCommand();
    try {
      const next = await invoke<MissionControlSnapshot>(request.command, request.args);
      applySnapshot(next);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      log(`start runtime inspection agent failed: ${message}`);
      throw error;
    }
  }, [applySnapshot, log]);

  const updateOwnerNavigationSettings = useCallback(
    async (settings: OwnerNavigationSettings, expectedRevision: number) => {
      const request = ownerNavigationSettingsCommand(settings, expectedRevision);
      try {
        const next = await invoke<MissionControlSnapshot>(request.command, request.args);
        applySnapshot(next);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        log(`update owner navigation settings failed: ${message}`);
        throw error;
      }
    },
    [applySnapshot, log],
  );

  const runRecommendationSnapshotCommand = useCallback(
    async (
      request: {
        command: string;
        args: Record<string, unknown>;
      },
      operation: string,
    ) => {
      try {
        const next = await invoke<MissionControlSnapshot>(
          request.command,
          request.args,
        );
        applySnapshot(next);
        return next;
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        log(`${operation} failed: ${message}`);
        throw error;
      }
    },
    [applySnapshot, log],
  );

  const refreshRecommendations = useCallback(
    (expectedRevision: number) =>
      runRecommendationSnapshotCommand(
        recommendationRefreshCommand(expectedRevision),
        "refresh recommendations",
      ),
    [runRecommendationSnapshotCommand],
  );

  const setRecommendationProactivity = useCallback(
    (proactivity: RecommendationProactivity, expectedRevision: number) =>
      runRecommendationSnapshotCommand(
        recommendationProactivityCommand(proactivity, expectedRevision),
        "set recommendation proactivity",
      ),
    [runRecommendationSnapshotCommand],
  );

  const setRecommendationDisposition = useCallback(
    (
      recommendationId: string,
      disposition: RecommendationDisposition,
      expectedRevision: number,
    ) =>
      runRecommendationSnapshotCommand(
        recommendationDispositionCommand(
          recommendationId,
          disposition,
          expectedRevision,
        ),
        `${disposition} recommendation`,
      ),
    [runRecommendationSnapshotCommand],
  );

  const executeRecommendation = useCallback(
    (recommendationId: string, expectedRevision: number) =>
      runRecommendationSnapshotCommand(
        recommendationExecutionCommand(recommendationId, expectedRevision),
        "execute recommendation",
      ),
    [runRecommendationSnapshotCommand],
  );

  const presentRecommendationEvidence = useCallback(
    (recommendationId: string, expectedRevision: number) =>
      runRecommendationSnapshotCommand(
        recommendationEvidenceCommand(recommendationId, expectedRevision),
        "present recommendation evidence",
      ),
    [runRecommendationSnapshotCommand],
  );

  const runMemorySnapshotCommand = useCallback(
    async (
      request: {
        command: string;
        args: Record<string, unknown>;
      },
      operation: string,
    ) => {
      try {
        const next = await invoke<MissionControlSnapshot>(
          request.command,
          request.args,
        );
        applySnapshot(next);
        return next;
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        log(`${operation} failed: ${message}`);
        throw error;
      }
    },
    [applySnapshot, log],
  );

  const updateOwnerMemorySettings = useCallback(
    (settings: OwnerMemorySettings, expectedRevision: number) =>
      runMemorySnapshotCommand(
        ownerMemorySettingsCommand(settings, expectedRevision),
        "update owner memory settings",
      ),
    [runMemorySnapshotCommand],
  );

  const mutateMemoryRecord = useCallback(
    (
      memoryId: string,
      action: MemoryMutationAction,
      expectedRevision: number,
      correctionContent?: string,
      reason?: string,
    ) =>
      runMemorySnapshotCommand(
        memoryRecordMutationCommand(
          memoryId,
          action,
          expectedRevision,
          correctionContent,
          reason,
        ),
        `${action} memory`,
      ),
    [runMemorySnapshotCommand],
  );

  const refreshLocalAnalytics = useCallback(
    async (expectedRevision: number) => {
      const request = localAnalyticsRefreshCommand(expectedRevision);
      try {
        const next = await invoke<MissionControlSnapshot>(
          request.command,
          request.args,
        );
        applySnapshot(next);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        log(`refresh local analytics failed: ${message}`);
        throw error;
      }
    },
    [applySnapshot, log],
  );

  const runSchedulingSnapshotCommand = useCallback(
    async (
      request: {
        command: string;
        args: Record<string, unknown>;
      },
      operation: string,
    ) => {
      try {
        const next = await invoke<MissionControlSnapshot>(
          request.command,
          request.args,
        );
        applySnapshot(next);
        return next;
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        log(`${operation} failed: ${message}`);
        throw error;
      }
    },
    [applySnapshot, log],
  );

  const createSafeHealthSchedule = useCallback(
    (expectedRevision: number) =>
      runSchedulingSnapshotCommand(
        createSafeHealthScheduleCommand(expectedRevision),
        "create safe health schedule",
      ),
    [runSchedulingSnapshotCommand],
  );

  const cancelSchedule = useCallback(
    (scheduleId: string, expectedRevision: number) =>
      runSchedulingSnapshotCommand(
        cancelScheduleCommand(scheduleId, expectedRevision),
        "cancel schedule",
      ),
    [runSchedulingSnapshotCommand],
  );

  const cancelScheduledJob = useCallback(
    (jobId: string, expectedRevision: number) =>
      runSchedulingSnapshotCommand(
        cancelScheduledJobCommand(jobId, expectedRevision),
        "cancel scheduled job",
      ),
    [runSchedulingSnapshotCommand],
  );

  const loadProjectStatusBriefing = useCallback(async (): Promise<unknown> => {
    try {
      const briefing = await invoke<unknown>("get_eevee_project_status_briefing");
      setRuntimeError(null);
      return briefing;
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      setRuntimeError(message);
      log(`project status briefing failed: ${message}`);
      throw error;
    }
  }, [log]);

  const revealProjectHealthResource = useCallback(
    async (resourceId: ProjectHealthResourceId): Promise<unknown> => {
      try {
        const receipt = await invoke<unknown>("reveal_project_health_resource", { resourceId });
        setRuntimeError(null);
        return receipt;
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        setRuntimeError(message);
        log(`supporting project resource failed: ${message}`);
        throw error;
      }
    },
    [log],
  );

  const narrateBriefing = useCallback(
    (
      segments: readonly VoiceNarrationSegment[],
      onEvent: (event: VoiceNarrationEvent) => void,
      // Which claim this narration makes on the floor.
      //
      // Defaults to a preempting "requested" claim, because eight of the ten
      // call sites are the owner asking for something and his request must
      // never be silently swallowed. The two that fire on their own — the
      // ambient breaking-news line and the night summary — pass their own
      // claimant and are dropped when she is already talking.
      //
      // This is the layer the first fix missed: `narrateBriefing` never goes
      // near `sendBrief`, so gating the four unprompted *callers* left the
      // news narration free to start on top of the greeting. Gating the one
      // definition covers every call site at once.
      claim: { as?: SpeechClaimant; preempt?: boolean } = {},
    ) => {
      const session = realtimeSession.current;
      if (!session) {
        return Promise.reject(new Error("Eevee narration is unavailable"));
      }
      const kind = claim.as ?? "requested";
      const preempt = claim.preempt ?? kind === "requested";
      if (!speechFloor.current.claim(kind, Date.now(), preempt)) {
        log(`${kind} narration dropped: ${speechFloor.current.heldBy(Date.now())} is speaking`);
        return Promise.reject(new Error("Eevee is already speaking"));
      }
      // Silence the speech-to-speech conversation first.
      //
      // `narrateSegments` claims exclusivity over the *cascade* — it disconnects
      // that session or supersedes its narration — and knows nothing about the
      // realtime socket, which holds its own hot microphone and its own
      // ElevenLabs player. Without this a briefing plays on top of a live
      // conversation: two Eevees talking at once, through the same speakers,
      // neither aware of the other.
      //
      // Stopping rather than pausing, because a briefing is long and a
      // microphone left hot through it would hear every word she says.
      realtimeVoice.stop();
      setRecording(false);
      // The floor is given back whether the narration finished or failed —
      // a rejected briefing that kept the claim would silence her until the
      // timeout.
      return session.narrateSegments(segments, onEvent).finally(() => {
        speechFloor.current.release();
      });
    },
    [log, realtimeVoice],
  );

  const interruptBriefingNarration = useCallback((reason = "owner_interrupted") => {
    realtimeSession.current?.interruptNarration(reason);
  }, []);

  const interruptCurrentOutput = useCallback(() => {
    realtimeSession.current?.interruptCurrentOutput();
    realtimeVoice.interruptSpeech();
  }, [realtimeVoice]);

  const observeAmbientBargeInput = useCallback((pcm: ArrayBuffer, rms: number) => {
    realtimeSession.current?.observeAmbientBargeInput(pcm, rms);
  }, []);

  const resetAmbientBargeInput = useCallback(() => {
    realtimeSession.current?.resetAmbientBargeInput();
  }, []);

  /** One-shot silent text generation through a dedicated Claude session. */
  const generateUtilityText = useCallback(async (prompt: string) => {
    const session = realtimeSession.current;
    if (!session) {
      throw new Error("Eevee text generation is unavailable");
    }
    return session.generateText(prompt);
  }, []);

  const deliverEmergencyConfirmationPrompt = useCallback(async (prompt: string) => {
    const session = realtimeSession.current;
    if (!session) return false;
    return session.deliverEmergencyConfirmationPrompt(prompt);
  }, []);

  const deliverAmbientInterruptionPrompt = useCallback((prompt: string) => {
    const session = realtimeSession.current;
    if (!session) return false;
    return session.deliverAmbientInterruptionPrompt(prompt);
  }, []);

  const focusEeveeWindow = useCallback(async () => {
    await invoke<void>("focus_eevee_window");
  }, []);

  const stopVoiceCapture = useCallback(async (reason: string): Promise<boolean> => {
    const session = realtimeSession.current;
    const cascadeEngaged = session?.isVoiceCaptureEngaged() ?? false;
    const socketEngaged = realtimeVoice.phase === "connecting" || realtimeVoice.active;
    if (!cascadeEngaged && !socketEngaged) return false;

    if (cascadeEngaged) session?.disconnect();
    if (socketEngaged) realtimeVoice.stop();
    setRecording(false);
    await transitionState("listening_stopped", reason).catch(() => undefined);
    return true;
  }, [transitionState, realtimeVoice]);

  const toggleVoiceCapture = useCallback(async () => {
    const session = realtimeSession.current;
    try {
      // Whichever ear is open (or still opening), the button closes it. This is
      // idempotent stop logic, not a state toggle: a mute event routed through a
      // speaker-only proactive session must never fall through and open input.
      if (await stopVoiceCapture("manual voice conversation stopped")) return;
      // One physical microphone owner. Ambient observation is allowed to
      // resume after this conversation closes, but it must release its tracks
      // before the addressed session asks for them.
      onBeforeVoiceCaptureStart.current?.();
      // Same idempotence as the shortcut path. The mic button is a second door
      // into one capability, and every fix applied to one door and not the other
      // is a bug that comes back through the one that was missed.
      for (const event of summonTransitions(visualState.current)) {
        await transitionState(event, "voice conversation started").catch((error) => {
          if (!isAlreadyListening(error)) throw error;
        });
      }
      setRecording(true);
      const taken = await coordinateVoiceOpening({
        cascade: async () => {
          if (!session) return false;
          return openPreparedCascadeVoice(session, () => realtimeVoice.stop());
        },
        stopSocket: () => realtimeVoice.stop(),
        log,
      });
      if (taken === null) {
        setRecording(false);
        throw new Error("Neither voice path could open.");
      }
      // Both doors greet. The gate is module-level, so whichever one he used
      // first spends the cooldown and the other stays quiet — two entry points
      // cannot double-greet him.
      greetOnSummon.current();
      log(`${taken} conversation started`);
    } catch (error) {
      setRecording(false);
      setRuntimeError(String(error));
      await transitionState("failure_raised", "microphone access failed").catch(() => undefined);
    }
  }, [transitionState, realtimeVoice, log, stopVoiceCapture]);

  const liveTasks = useMemo(
    () =>
      (snapshot?.active_tasks ?? []).filter((task) =>
        ["running", "waitingforapproval", "waiting_for_approval"].includes(
          task.status.replaceAll(" ", "").toLowerCase(),
        ),
      ),
    [snapshot],
  );

  // Outside the Tauri shell (plain-browser dev) the bridge is always offline;
  // that's an expected environment, not a fault, so show the flagship idle
  // visual instead of parking the orb in the error state. Derived from the
  // environment itself — never from which message last landed in the shared
  // runtimeError channel. The error text still reaches the HUD.
  const offlineBridge = typeof window === "undefined" || !window.__TAURI__;

  return {
    snapshot,
    visualState: visualStateForVoicePhase(
      (snapshot?.application_state.state
        ?? (offlineBridge ? "idle" : runtimeError ? "error" : "dormant")) as EeveeVisualState,
      realtime.phase,
    ),
    transitionState,
    setDevelopmentState,
    runtimeError,
    recording,
    streamingReply,
    composing,
    liveTasks,
    submitCommand,
    toggleVoiceCapture,
    approve,
    deny,
    cancelGoalExecution,
    pauseGoalExecution,
    pauseAllGoalExecution: (expectedRevision: number) =>
      mutateAllGoalExecution("pause", expectedRevision),
    reprioritizeGoalExecution,
    resumeAllGoalExecution: (expectedRevision: number) =>
      mutateAllGoalExecution("resume", expectedRevision),
    resumeGoalExecution,
    startPlannedGoal,
    startRuntimeInspectionGoal,
    startRuntimeInspectionAgent,
    updateOwnerNavigationSettings,
    refreshRecommendations,
    setRecommendationProactivity,
    setRecommendationDisposition,
    executeRecommendation,
    presentRecommendationEvidence,
    updateOwnerMemorySettings,
    mutateMemoryRecord,
    refreshLocalAnalytics,
    createSafeHealthSchedule,
    cancelSchedule,
    cancelScheduledJob,
    loadProjectStatusBriefing,
    revealProjectHealthResource,
    narrateBriefing,
    generateUtilityText,
    deliverEmergencyConfirmationPrompt,
    deliverAmbientInterruptionPrompt,
    interruptBriefingNarration,
    interruptCurrentOutput,
    observeAmbientBargeInput,
    resetAmbientBargeInput,
    focusEeveeWindow,
    refresh,
    realtime,
    /** Whether the owner has switched the microphone off, and how to flip it. */
    micMuted: realtimeVoice.muted,
    toggleMicMute: realtimeVoice.toggleMute,
  };
}
