import { describe, expect, it, vi } from "vitest";
import {
  applyVoiceCaptureUiAction,
  openVoiceConversation,
  coordinateProactiveSpeech,
  coordinateVoiceOpening,
  openPreparedCascadeVoice,
  OWNER_CONVERSATION_QUIET_MS,
  proactiveSpeechDelay,
  selectBriefVoiceSurface,
  armWakeWordWithMicrophoneGrant,
  isAlreadyListening,
  summonTransitions,
  cancelScheduleCommand,
  cancelScheduledJobCommand,
  createSafeHealthScheduleCommand,
  createDeputyAcknowledgementRetrier,
  deputyReportAcknowledgementCommand,
  deputySpeechIdentity,
  EEVEE_REPAIR_STATUS_EVENT,
  goalExecutionCommand,
  allGoalExecutionCommand,
  reprioritizeGoalCommand,
  localAnalyticsRefreshCommand,
  monitoredUpdates,
  memoryRecordMutationCommand,
  ownerMemorySettingsCommand,
  ownerNavigationSettingsCommand,
  plannedGoalCommand,
  recommendationDispositionCommand,
  recommendationEvidenceCommand,
  recommendationExecutionCommand,
  recommendationProactivityCommand,
  recommendationRefreshCommand,
  repairStatusAcknowledgementCommand,
  repairStatusDelivery,
  repairSpeechBlockedByQuietHours,
  retainListenerUnlessDisposed,
  safelyUnlisten,
  runtimeInspectionAgentCommand,
  runtimeInspectionGoalCommand,
  runtimeSurfaceReading,
  screenFollowupDelivery,
  SCREEN_FOLLOWUP_EVENT_PREFIX,
  shouldApplySnapshotRevision,
  submitRealtimeTextCommand,
  toggleRealtimeVoiceCapture,
  visualStateForVoicePhase,
  wakeEarnsGreeting,
} from "./useEeveeRuntime";
import type { MicrophoneGrant } from "./microphoneGrant";
import type { MissionControlSnapshot } from "./types";
import { createSpeechQueue } from "./speechQueue";

describe("screen follow-along delivery", () => {
  it("accepts only a versioned, state-bound transition", () => {
    const packet = {
      guidance_id: "screen-123",
      owner_request: "Walk me through this",
      instructions: "Click Next.",
      observation: { state_digest: "sha256:abc", application: "Safari" },
    };
    const payload = `${SCREEN_FOLLOWUP_EVENT_PREFIX}${JSON.stringify(packet)}`;
    expect(screenFollowupDelivery(payload)).toEqual({
      brief: payload,
      identity: "screen-followup:screen-123:sha256:abc",
    });
    expect(screenFollowupDelivery(JSON.stringify(packet))).toBeNull();
    expect(screenFollowupDelivery(`${SCREEN_FOLLOWUP_EVENT_PREFIX}{broken`)).toBeNull();
  });
});

describe("owner conversation priority", () => {
  it("holds routine proactive speech for the owner conversation window", () => {
    expect(proactiveSpeechDelay(1_000, 1_000 + OWNER_CONVERSATION_QUIET_MS, false))
      .toBe(OWNER_CONVERSATION_QUIET_MS);
    expect(proactiveSpeechDelay(91_000, 91_000, false)).toBe(0);
  });

  it("never delays an explicitly urgent interjection", () => {
    expect(proactiveSpeechDelay(1_000, 999_999, true)).toBe(0);
  });
});

describe("goal execution runtime contract", () => {
  it("reports only verified live YouTube analytics as a YouTube monitor", () => {
    const state = {
      analytics: {
        snapshots: [
          {
            source_id: "eevee.local-runtime",
            availability: "available",
            receipt_verified: true,
            fixture: false,
            value: "99",
            metric_name: "successful tool calls",
            unit: "calls",
          },
          {
            source_id: "eevee.youtube-analytics",
            availability: "available",
            receipt_verified: false,
            fixture: false,
            value: "5000",
            metric_name: "views",
            unit: "views",
          },
          {
            source_id: "eevee.youtube-analytics",
            availability: "available",
            receipt_verified: true,
            fixture: false,
            value: "2459",
            metric_name: "new downloads",
            unit: "downloads",
          },
        ],
      },
    } as unknown as MissionControlSnapshot;

    expect(monitoredUpdates(state)).toEqual([{
      name: "the YouTube channel",
      update: "new downloads: 2459 downloads",
    }]);
  });

  it("maps goal actions to revision-bound runtime commands", () => {
    expect(goalExecutionCommand("cancel", "goal-17", 4)).toEqual({
      command: "cancel_goal_execution",
      args: { goalId: "goal-17", expectedRevision: 4 },
    });
    expect(goalExecutionCommand("resume", "goal-17", 5)).toEqual({
      command: "resume_goal_execution",
      args: { goalId: "goal-17", expectedRevision: 5 },
    });
    expect(goalExecutionCommand("pause", "goal-17", 6)).toEqual({
      command: "pause_goal_execution",
      args: { goalId: "goal-17", expectedRevision: 6 },
    });
    expect(reprioritizeGoalCommand("goal-17", "critical", 7)).toEqual({
      command: "reprioritize_goal_execution",
      args: { goalId: "goal-17", priority: "critical", expectedRevision: 7 },
    });
    expect(allGoalExecutionCommand("pause", 8)).toEqual({
      command: "pause_all_goal_execution",
      args: { expectedRevision: 8 },
    });
    expect(runtimeInspectionGoalCommand()).toEqual({
      command: "start_goal_execution",
      args: {
        ownerRequest: "Verify Eevee runtime health",
        objective: "Inspect Eevee runtime and verify it is ready",
        toolId: "eevee.runtime.inspect",
        arguments: {},
      },
    });
    expect(runtimeInspectionAgentCommand()).toEqual({
      command: "start_runtime_agent_inspection",
      args: {},
    });
    expect(plannedGoalCommand("Inspect the repository", "Inspect the repository")).toEqual({
      command: "start_planned_goal_execution",
      args: {
        ownerRequest: "Inspect the repository",
        objective: "Inspect the repository",
      },
    });
  });

  it("accepts only a valid snapshot revision newer than the applied revision", () => {
    expect(shouldApplySnapshotRevision(-1, 0)).toBe(true);
    expect(shouldApplySnapshotRevision(7, 8)).toBe(true);
    expect(shouldApplySnapshotRevision(7, 7)).toBe(false);
    expect(shouldApplySnapshotRevision(7, 6)).toBe(false);
    expect(shouldApplySnapshotRevision(7, Number.NaN)).toBe(false);
  });

  it("keeps a live runtime connected while surfacing a voice fallback", () => {
    const live = {} as MissionControlSnapshot;
    const voiceError = "ElevenLabs narration could not start.";

    expect(runtimeSurfaceReading(live, null, voiceError)).toEqual({
      connected: true,
      issue: voiceError,
    });
    expect(
      runtimeSurfaceReading(live, "Mission Control snapshot failed.", voiceError),
    ).toEqual({
      connected: false,
      issue: "Mission Control snapshot failed.",
    });
    expect(runtimeSurfaceReading(null, null, voiceError)).toEqual({
      connected: false,
      issue: voiceError,
    });
  });

  it("never routes a Claude voice fallback into the runtime error channel", async () => {
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );

    expect(source).toContain("onFallback: () => undefined,");
    expect(source).not.toContain(
      "onFallback: (message) => setRuntimeError(message)",
    );
  });

  it("persists owner navigation settings against the observed snapshot revision", () => {
    const settings = {
      show_supporting_apps_automatically: false,
      ask_before_opening_apps: true,
      briefing_display_mode: "workspace",
    } as const;

    expect(ownerNavigationSettingsCommand(settings, 12)).toEqual({
      command: "update_owner_navigation_settings",
      args: { settings, expectedRevision: 12 },
    });
  });

  it("binds every recommendation mutation to the observed snapshot revision", () => {
    expect(recommendationRefreshCommand(20)).toEqual({
      command: "refresh_recommendations",
      args: { expectedRevision: 20 },
    });
    expect(recommendationProactivityCommand("chief_of_staff", 21)).toEqual({
      command: "set_recommendation_proactivity",
      args: { proactivity: "chief_of_staff", expectedRevision: 21 },
    });
    expect(
      recommendationDispositionCommand("rec-1", "reject", 22),
    ).toEqual({
      command: "set_recommendation_disposition",
      args: {
        recommendationId: "rec-1",
        disposition: "reject",
        expectedRevision: 22,
      },
    });
    expect(recommendationExecutionCommand("rec-1", 23)).toEqual({
      command: "execute_recommendation",
      args: { recommendationId: "rec-1", expectedRevision: 23 },
    });
    expect(recommendationEvidenceCommand("rec-1", 24)).toEqual({
      command: "present_recommendation_evidence",
      args: { recommendationId: "rec-1", expectedRevision: 24 },
    });
  });

  it("binds owner memory controls to exact records and snapshot revisions", () => {
    const settings = {
      memory_enabled: false,
      learning_enabled: true,
      allow_sensitive_storage: false,
      allow_sensitive_recall: false,
      allow_external_recall: false,
      allow_agent_recall: true,
      allow_provider_recall: false,
    } as const;

    expect(ownerMemorySettingsCommand(settings, 31)).toEqual({
      command: "update_owner_memory_settings",
      args: { settings, expectedRevision: 31 },
    });
    expect(
      memoryRecordMutationCommand("memory-1", "confirm", 32),
    ).toEqual({
      command: "mutate_memory_record",
      args: {
        memoryId: "memory-1",
        action: "confirm",
        expectedRevision: 32,
      },
    });
    expect(
      memoryRecordMutationCommand(
        "memory-2",
        "correct",
        33,
        "Use the corrected owner preference.",
        "Owner corrected the inferred preference.",
      ),
    ).toEqual({
      command: "mutate_memory_record",
      args: {
        memoryId: "memory-2",
        action: "correct",
        expectedRevision: 33,
        correctionContent: "Use the corrected owner preference.",
        reason: "Owner corrected the inferred preference.",
      },
    });
    expect(
      memoryRecordMutationCommand("memory-3", "delete", 34),
    ).toEqual({
      command: "mutate_memory_record",
      args: {
        memoryId: "memory-3",
        action: "delete",
        expectedRevision: 34,
      },
    });
  });

  it("binds local analytics refresh to the observed snapshot revision", () => {
    expect(localAnalyticsRefreshCommand(41)).toEqual({
      command: "refresh_local_analytics",
      args: { expectedRevision: 41 },
    });
  });

  it("binds every scheduler mutation to one observed snapshot revision", () => {
    expect(createSafeHealthScheduleCommand(50)).toEqual({
      command: "create_safe_health_schedule",
      args: { expectedRevision: 50 },
    });
    expect(cancelScheduleCommand("schedule-1", 51)).toEqual({
      command: "cancel_schedule",
      args: { scheduleId: "schedule-1", expectedRevision: 51 },
    });
    expect(cancelScheduledJobCommand("job-1", 52)).toEqual({
      command: "cancel_scheduled_job",
      args: { jobId: "job-1", expectedRevision: 52 },
    });
  });

  it("acknowledges only a finished deputy report with its exact job id", () => {
    expect(
      deputyReportAcknowledgementCommand({
        kind: "finished",
        job_id: "deputy-42",
        brief: "The work is done.",
      }),
    ).toEqual({
      command: "acknowledge_deputy_report",
      args: { jobId: "deputy-42" },
    });
    expect(deputySpeechIdentity({
      kind: "finished",
      job_id: "deputy-42",
      brief: "The work is done.",
    })).toBe("deputy:deputy-42");
    expect(
      deputyReportAcknowledgementCommand({
        kind: "checkin",
        job_id: null,
        brief: "Still running.",
      }),
    ).toBeNull();
    expect(
      deputyReportAcknowledgementCommand({
        kind: "question",
        job_id: null,
        brief: "Was that you?",
      }),
    ).toBeNull();
  });

  it("binds a repair deputy acknowledgement to the exact generation spoken", () => {
    const repairDeputy = {
      kind: "finished" as const,
      job_id: "deputy-repair-42",
      brief: "The patch is verified and deployment is pending.",
      repair_id: "repair-42",
      repair_generation: 7,
    };
    expect(deputyReportAcknowledgementCommand(repairDeputy)).toEqual({
      command: "acknowledge_deputy_report",
      args: {
        jobId: "deputy-repair-42",
        repairId: "repair-42",
        repairGeneration: 7,
      },
    });
    expect(deputySpeechIdentity(repairDeputy)).toBe("repair:repair-42:7");
    const sharedLaneQueue = createSpeechQueue();
    expect(sharedLaneQueue.enqueue({
      kind: "deputy",
      brief: repairDeputy.brief,
      identity: deputySpeechIdentity(repairDeputy),
    }, 0)).toBe(true);
    expect(sharedLaneQueue.enqueue({
      kind: "deputy",
      brief: "Patch verified. Deployment remains pending.",
      identity: repairStatusDelivery({
        repair_id: "repair-42",
        generation: 7,
        brief: "Patch verified. Deployment remains pending.",
      })!.identity,
    }, 1)).toBe(false);
    expect(
      deputyReportAcknowledgementCommand({
        kind: "finished",
        job_id: "deputy-repair-42",
        brief: "Incomplete repair identity.",
        repair_id: "repair-42",
      }),
    ).toBeNull();
    expect(
      deputyReportAcknowledgementCommand({
        kind: "finished",
        job_id: "deputy-repair-42",
        brief: "Invalid repair generation.",
        repair_id: "repair-42",
        repair_generation: -1,
      }),
    ).toBeNull();
  });

  it("builds a concise generation-bound repair delivery and acknowledgement", () => {
    const event = {
      repair_id: "repair-42",
      generation: 7,
      brief: "  Patch verified. Deployment is pending.  ",
    };
    expect(EEVEE_REPAIR_STATUS_EVENT).toBe("eevee://repair-status");
    expect(repairStatusAcknowledgementCommand(event)).toEqual({
      command: "acknowledge_repair_notice",
      args: { repairId: "repair-42", generation: 7 },
    });
    expect(repairStatusDelivery(event)).toEqual({
      identity: "repair:repair-42:7",
      brief: "Patch verified. Deployment is pending.",
      acknowledgement: {
        command: "acknowledge_repair_notice",
        args: { repairId: "repair-42", generation: 7 },
      },
    });
    expect(repairStatusDelivery({ ...event, generation: 8 })?.identity).toBe(
      "repair:repair-42:8",
    );

    const wall = repairStatusDelivery({
      repair_id: "repair-43",
      generation: 0,
      brief: "🙂".repeat(600),
    });
    expect(Array.from(wall!.brief)).toHaveLength(480);
    expect(wall!.brief.endsWith("…")).toBe(true);
    expect(repairStatusDelivery({
      repair_id: "../escape",
      generation: 0,
      brief: "invalid id",
    })).toBeNull();
    expect(repairStatusDelivery({
      repair_id: "repair-44",
      generation: 0,
      brief: "   ",
    })).toBeNull();
  });

  it("drops only repair speech when quiet hours close before playback", () => {
    expect(repairSpeechBlockedByQuietHours("repair:repair-42:7", false)).toBe(true);
    expect(repairSpeechBlockedByQuietHours("repair:repair-42:7", true)).toBe(false);
    expect(repairSpeechBlockedByQuietHours("deputy:deputy-42", false)).toBe(false);
    expect(repairSpeechBlockedByQuietHours(undefined, false)).toBe(false);
  });

  it("retries one deputy acknowledgement in the background without multiplying by job id", async () => {
    const scheduled: Array<{ retry: () => void; delayMs: number }> = [];
    const retrier = createDeputyAcknowledgementRetrier((retry, delayMs) => {
      scheduled.push({ retry, delayMs });
    });
    let failuresRemaining = 2;
    const acknowledge = vi.fn(async () => {
      if (failuresRemaining > 0) {
        failuresRemaining -= 1;
        throw new Error("injected save failure containing report text");
      }
    });
    const onFailure = vi.fn();
    const onSuccess = vi.fn();
    const flush = async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    };

    expect(
      retrier.acknowledge("deputy-42", acknowledge, onFailure, onSuccess),
    ).toBe(true);
    expect(
      retrier.acknowledge("deputy-42", acknowledge, onFailure, onSuccess),
    ).toBe(false);
    await flush();
    expect(acknowledge).toHaveBeenCalledTimes(1);
    expect(scheduled.map(({ delayMs }) => delayMs)).toEqual([1_000]);
    expect(onFailure).toHaveBeenLastCalledWith(1, 1_000);
    expect(retrier.pending("deputy-42")).toBe(true);

    scheduled.shift()!.retry();
    await flush();
    expect(acknowledge).toHaveBeenCalledTimes(2);
    expect(scheduled.map(({ delayMs }) => delayMs)).toEqual([2_000]);
    expect(onFailure).toHaveBeenLastCalledWith(2, 2_000);

    scheduled.shift()!.retry();
    await flush();
    expect(acknowledge).toHaveBeenCalledTimes(3);
    expect(onSuccess).toHaveBeenCalledOnce();
    expect(retrier.pending("deputy-42")).toBe(false);
  });

  it("lets the observed voice phase drive the core while preserving idle runtime state", () => {
    expect(visualStateForVoicePhase("monitoring", "speaking")).toBe("speaking");
    expect(visualStateForVoicePhase("dispatching", "thinking")).toBe("thinking");
    expect(visualStateForVoicePhase("idle", "transcribing")).toBe("listening");
    expect(visualStateForVoicePhase("awaiting_approval", "idle")).toBe("awaiting_approval");
  });

  it("unregisters a listener that resolves after the runtime is disposed", async () => {
    let resolveRegistration: ((unlisten: () => void) => void) | undefined;
    const registration = new Promise<() => void>((resolve) => {
      resolveRegistration = resolve;
    });
    const unlisten = vi.fn();
    const retained = retainListenerUnlessDisposed(registration, () => true);

    resolveRegistration?.(unlisten);

    await expect(retained).resolves.toBeUndefined();
    expect(unlisten).toHaveBeenCalledOnce();
  });

  it("contains an asynchronous unlisten failure after a webview recovery", async () => {
    const unlisten = vi.fn().mockRejectedValue(new Error("listener table is gone"));
    safelyUnlisten(unlisten);
    await Promise.resolve();
    expect(unlisten).toHaveBeenCalledOnce();
  });
});

// The `activateRealtimeFromShortcut` suite stood here. The function greeted
// through `beginGreetingTurn` and spent the shared greeting gate doing it, so
// the composed opening never fired on the shortcut door — the exact
// one-door-different-from-the-others drift its own doc warned about. The
// behaviours its tests pinned live on: the summon-idempotence cases are
// `summonTransitions`' own suite, the path choice is `openVoiceConversation`'s,
// and the gate cooldown and its night-silence composition are pinned in
// `greetingModel.test.ts`, where the gate lives.

describe("submitRealtimeTextCommand", () => {
  it("does not let an older text request reclaim ownership after context sync", async () => {
    let resolveContext: (() => void) | undefined;
    let signalContextStarted: (() => void) | undefined;
    const contextStarted = new Promise<void>((resolve) => {
      signalContextStarted = resolve;
    });
    const context = new Promise<void>((resolve) => {
      resolveContext = resolve;
    });
    const ownership = {
      requestSequence: 1,
      connectionEpoch: 1,
      listensForVoice: false,
    } as const;
    let ownsRequest = true;
    const session = {
      isVoiceActive: () => false,
      isVoiceCaptureEngaged: () => false,
      connect: vi.fn(async () => ownership),
      isConnectionOwner: vi.fn(() => ownsRequest),
      syncContext: vi.fn(async () => {
        signalContextStarted?.();
        return context;
      }),
      sendText: vi.fn(() => true),
    };

    const submitting = submitRealtimeTextCommand(session, "Older text request", vi.fn());
    await contextStarted;
    ownsRequest = false;
    resolveContext?.();

    await expect(submitting).resolves.toBe(false);
    expect(session.sendText).not.toHaveBeenCalled();
  });

  it("stops an in-flight voice capture before a typed request proceeds", async () => {
    const calls: string[] = [];
    const ownership = {
      requestSequence: 2,
      connectionEpoch: 1,
      listensForVoice: false,
    } as const;
    const session = {
      isVoiceActive: () => false,
      isVoiceCaptureEngaged: () => true,
      connect: vi.fn(async () => {
        calls.push("connect-text");
        return ownership;
      }),
      isConnectionOwner: vi.fn(() => true),
      syncContext: vi.fn(async () => {
        calls.push("sync-context");
      }),
      sendText: vi.fn(() => {
        calls.push("send-text");
        return true;
      }),
    };
    const stopVisibleVoice = vi.fn(async () => {
      calls.push("stop-visible-voice");
    });

    await expect(
      submitRealtimeTextCommand(session, "Typed command", stopVisibleVoice),
    ).resolves.toBe(true);

    expect(stopVisibleVoice).toHaveBeenCalledOnce();
    expect(calls).toEqual([
      "connect-text",
      "stop-visible-voice",
      "sync-context",
      "send-text",
    ]);
  });
});

describe("toggleRealtimeVoiceCapture", () => {
  it("stops an in-flight arm without sending a duplicate listening start", async () => {
    const session = {
      isVoiceActive: () => false,
      isVoiceCaptureEngaged: () => true,
      connect: vi.fn(async () => ({ requestSequence: 1 })),
      disconnect: vi.fn(),
      beginGreetingTurn: vi.fn(async () => true),
    };
    const transitionState = vi.fn(async () => undefined);
    const setRecording = vi.fn();

    await expect(
      toggleRealtimeVoiceCapture(session, transitionState, setRecording),
    ).resolves.toBe(false);

    expect(session.disconnect).toHaveBeenCalledOnce();
    expect(session.connect).not.toHaveBeenCalled();
    expect(setRecording).toHaveBeenCalledOnce();
    expect(setRecording).toHaveBeenCalledWith(false);
    expect(transitionState).toHaveBeenCalledOnce();
    expect(transitionState).toHaveBeenCalledWith(
      "listening_stopped",
      "manual Claude voice conversation stopped",
    );
    expect(transitionState).not.toHaveBeenCalledWith(
      "listening_started",
      expect.any(String),
    );
  });
});

describe("summonTransitions", () => {
  it("says nothing when she is already listening", () => {
    // The bug that made the shortcut look dead. The realtime socket holds the
    // microphone open, so by the time he reaches for the key she is usually
    // already in `listening` — and announcing ListeningStarted at the machine
    // then throws.
    expect(summonTransitions("listening")).toEqual([]);
  });

  it("recovers first when a previous press left her stuck in error", () => {
    // From his log, two presses seconds apart:
    //     Listening cannot handle ListeningStarted
    //     Error     cannot handle ListeningStarted
    // One press broke the shortcut until restart.
    expect(summonTransitions("error")).toEqual(["recovered", "listening_started"]);
  });

  it("announces the summon from any ordinary state", () => {
    for (const state of ["idle", "sleeping", "assisting", "warning"] as const) {
      expect(summonTransitions(state)).toEqual(["listening_started"]);
    }
  });
});

/**
 * The door he actually uses, and the reason it stayed shut.
 *
 * He asked for the machine to lead when he wakes it — "Good evening Boss,
 * pulling up the app stats now" — and the wake word was the one door that never
 * greeted at all: two `greetOnSummon` call sites, the shortcut and the
 * microphone button, and none on the wake path, while the doc above that ref
 * claimed all three landed there.
 *
 * The half of this that matters more is the second: `hey_friday.onnx` fires on
 * cadence, so an unconditional greeting on the wake event is a rundown read
 * aloud at a room that said "they tried it". Both halves are pinned here,
 * because a fix that only restores the greeting is a regression.
 */
describe("wakeEarnsGreeting", () => {
  it("greets once the bare word's intent check confirms he meant her", () => {
    expect(
      wakeEarnsGreeting({
        unprompted: false,
        transcript: "Eevee, what happened to the channel overnight?",
        addressed: true,
      }),
    ).toBe(true);
  });

  it("stays silent on a bare word he did not address to her", () => {
    // The same verdict that stands her down. She heard her name inside a
    // sentence about something else; opening a rundown over it is the exact
    // behaviour the bare phrase arms silently to avoid.
    expect(
      wakeEarnsGreeting({
        unprompted: false,
        transcript: "the Eevee build is broken again",
        addressed: false,
      }),
    ).toBe(false);
  });

  it("stays silent while the intent check has not answered yet", () => {
    // `classify_wake_intent` failing or still in flight is not a confirmation.
    // Treating a missing verdict as a yes would greet on every wake the runtime
    // could not classify — which includes every wake with the runtime down.
    expect(
      wakeEarnsGreeting({ unprompted: false, transcript: "Eevee" }),
    ).toBe(false);
  });

  it("greets an unprompted wake he really addressed to her", () => {
    expect(
      wakeEarnsGreeting({
        unprompted: true,
        transcript: "Hey Eevee",
        addressed: true,
      }),
    ).toBe(true);
  });

  it("stays silent on the false accepts the spotter is known to make", () => {
    // Measured through `tools/wake-sidecar/evaluate.sh` on 2026-08-02, all of
    // these clear the shipped 0.66 threshold — two of them above the quietest
    // genuine "hey, Eevee". If this test ever goes green-to-red, she is reading
    // his day out at an empty kitchen.
    //
    // The first version of this loop asserted
    // `.toBe(heard.toLowerCase().includes("eevee"))` — the expectation computed
    // from the input rather than from the property — so it was green while
    // PINNING that "stay Eevee" greets. Three of the seven measured false
    // accepts carry her name as a whole word ("stay Eevee", "make Eevee",
    // "played Eevee"), which is precisely why a name-token match cannot be the
    // gate. Every one of these must be silent, and the expectation is now the
    // flat literal `false` so it cannot quietly agree with a regression again.
    for (const heard of [
      "stay Eevee",
      "make Eevee",
      "played Eevee",
      "they tried it",
      "they fried it",
    ]) {
      expect(
        wakeEarnsGreeting({ unprompted: true, transcript: heard, addressed: false }),
      ).toBe(false);
      // And with no verdict at all — the classifier down, or still in flight —
      // the answer is still silence rather than a greeting.
      expect(wakeEarnsGreeting({ unprompted: true, transcript: heard })).toBe(
        false,
      );
    }
  });

  it("stays silent when the wake moment transcribed to nothing", () => {
    // `wakeWordHeardIn` answers an empty transcript with `true` on purpose —
    // there it guards LISTENING, and "no evidence" must never become a mute
    // button. A greeting is the other direction: it needs evidence FOR.
    for (const heard of ["", "   "]) {
      expect(wakeEarnsGreeting({ unprompted: true, transcript: heard })).toBe(false);
    }
  });

  it("is what both wake branches actually consult", async () => {
    // The defect was never a wrong rule; it was that no rule ran. A pure
    // function nothing calls is the dominant bug in this codebase, and it is
    // precisely what the wake path had.
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    const code = source
      .split("\n")
      .filter((line) => !line.trim().startsWith("//") && !line.trim().startsWith("*"));
    // Four doors' worth of greeting: the shortcut, the microphone button, and
    // the two wake confirmations — the bare word's verdict and the unprompted
    // phrase's transcript.
    expect(code.filter((line) => line.includes("greetOnSummon.current()"))).toHaveLength(4);
    expect(
      code.filter((line) => line.includes("wakeEarnsGreeting({"))
    ).toHaveLength(2);
  });
});

describe("isAlreadyListening", () => {
  it("recognises the machine's own refusal", () => {
    expect(isAlreadyListening(new Error("invalid Eevee state transition: Listening cannot handle ListeningStarted"))).toBe(true);
  });

  it("does not swallow a real failure", () => {
    // If this ever returns true for a genuine error, a broken summon becomes a
    // silent one — which is the failure mode that cost this afternoon.
    expect(isAlreadyListening(new Error("Claude voice session is unavailable"))).toBe(false);
    expect(isAlreadyListening(new Error("websocket closed"))).toBe(false);
  });
});

// The SUMMON_GREETING_BRIEF suite stood here, pinning the stance of a greeting
// constant that reached nothing: `hermesGreetingPrompt` writes its own
// instruction and never read it, and the door that once carried it is gone.
// The stance itself — a view rather than a readout, a range never an invented
// figure, bounded length — is pinned where the greeting actually happens now:
// the opening beats in `speechQueue.test.ts`.

describe("arming the wake word", () => {
  function harness(grant: MicrophoneGrant, disposedAfter = Number.MAX_SAFE_INTEGER) {
    const calls: string[] = [];
    const args: Record<string, unknown>[] = [];
    const logged: string[] = [];
    let steps = 0;
    return {
      calls,
      args,
      logged,
      deps: {
        grant: async () => {
          calls.push("grant");
          return grant;
        },
        invoke: async (command: string, callArgs?: Record<string, unknown>) => {
          calls.push(command);
          args.push(callArgs ?? {});
          return undefined;
        },
        log: (message: string) => logged.push(message),
        isDisposed: () => (steps += 1) > disposedAfter,
      },
    };
  }

  it("settles the microphone before spawning the helper", async () => {
    // The order is the whole fix. A helper spawned first has no window to show
    // the permission prompt in and waits for it forever.
    const h = harness({ granted: true });

    await armWakeWordWithMicrophoneGrant(h.deps);

    expect(h.calls).toEqual([
      "report_microphone_state",
      "grant",
      "report_microphone_state",
      "start_wake_word",
    ]);
    // The ask is announced before it is made: it can outlive the launch by any
    // amount of time, and an unannounced wait reads exactly like a hang.
    expect(h.args[0]).toEqual({ state: "asking", reason: null });
    expect(h.args[1]).toEqual({ state: "granted", reason: null });
    expect(h.logged).toEqual(["asking for the microphone", "wake word armed"]);
  });

  it("does not open a microphone the owner just refused", async () => {
    const h = harness({ granted: false, reason: "no microphone input device is available" });

    await armWakeWordWithMicrophoneGrant(h.deps);

    expect(h.calls).not.toContain("start_wake_word");
    // Still reported, so `wake_word_status` has a reason to show instead of a
    // bare "not listening" — no helper exists to supply one.
    expect(h.args[1]).toEqual({
      state: "refused",
      reason: "no microphone input device is available",
    });
    expect(h.logged).toEqual([
      "asking for the microphone",
      "wake word not listening: no microphone input device is available",
    ]);
  });

  it("arms nothing once the surface that asked has gone", async () => {
    // An always-on microphone outliving the surface that armed it is the
    // consent problem the teardown exists to prevent.
    const h = harness({ granted: true }, 0);

    await armWakeWordWithMicrophoneGrant(h.deps);

    expect(h.calls).toEqual(["report_microphone_state", "grant"]);
  });

  it("still arms when the report cannot be delivered", async () => {
    // The report is diagnostics. A runtime that rejected it is not a reason to
    // leave him without a wake word he granted the microphone for.
    const calls: string[] = [];
    await armWakeWordWithMicrophoneGrant({
      grant: async () => ({ granted: true }),
      invoke: async (command: string) => {
        calls.push(command);
        if (command === "report_microphone_state") throw new Error("no such command");
        return undefined;
      },
      log: () => undefined,
      isDisposed: () => false,
    });

    expect(calls).toEqual([
      "report_microphone_state",
      "report_microphone_state",
      "start_wake_word",
    ]);
  });
});

describe("holding an unprompted line while she is speaking", () => {
  // The queue's own `inFlight` is set only by `next()`, so it knows nothing
  // about a turn Connor started. `deliverNudge` used to stop the collision by
  // dropping the line; dropping lost occasions the Rust side had already marked
  // spent. Holding is the fix, and the drain is where it has to happen.
  function drainWith(phase: string) {
    const queue = createSpeechQueue();
    queue.enqueue({ kind: "care-nudge", brief: "stand up" }, 0);
    const spoken: string[] = [];
    // The production drain, reduced to the branch under test.
    const drain = () => {
      if (phase === "speaking") return;
      const next = queue.next(Date.now());
      if (!next) return;
      spoken.push(next.brief);
    };
    drain();
    return { spoken, queue };
  }

  it("says nothing into a turn already in progress", () => {
    const { spoken, queue } = drainWith("speaking");
    expect(spoken).toEqual([]);
    // Held, not lost — this is the whole difference from the old drop.
    expect(queue.waiting()).toBe(1);
  });

  it("says it once she has stopped", () => {
    const { spoken } = drainWith("idle");
    expect(spoken).toEqual(["stand up"]);
  });
});

describe("one voice per process, however many times the hook mounts", () => {
  it("commits reminder and deputy delivery only after playback settles", async () => {
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    expect(source).not.toContain("next.onSpoken?.();");
    expect(source).toContain("if (delivered) acknowledge?.();");
    expect(source).toContain("pendingSpokenAcknowledgement.current = next.onSpoken;");
  });

  it("retains repair notices until spoken and durably acknowledged", async () => {
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    const listenerStart = source.indexOf(
      "unlistenRepair = await retainListenerUnlessDisposed(",
    );
    const listenerEnd = source.indexOf(
      "unlistenReturn = await retainListenerUnlessDisposed(",
      listenerStart,
    );
    expect(listenerStart).toBeGreaterThan(-1);
    expect(listenerEnd).toBeGreaterThan(listenerStart);
    const listener = source.slice(listenerStart, listenerEnd);
    expect(listener).toContain(
      "window.__TAURI__.event.listen<RepairStatusEvent>(",
    );
    expect(listener).toContain("EEVEE_REPAIR_STATUS_EVENT");
    expect(listener).toContain('speakUnprompted("deputy", brief, {');
    expect(listener).toContain("sharedSpeechQueue.retainIdentity(identity);");
    expect(listener).toContain(
      "sharedDeputyAcknowledgementRetrier.acknowledge(",
    );
    expect(listener).toContain("sharedSpeechQueue.releaseIdentity(identity);");
    const onSpoken = listener.indexOf("onSpoken: () => {");
    const durableInvoke = listener.indexOf(
      "() => invoke(acknowledgement.command, acknowledgement.args)",
    );
    expect(onSpoken).toBeGreaterThan(-1);
    expect(durableInvoke).toBeGreaterThan(onSpoken);
    expect(listener.slice(0, onSpoken)).not.toContain(
      "invoke(acknowledgement.command",
    );
    expect(source).toContain("safelyUnlisten(unlistenRepair);");
  });

  it("shares repair identity across deputy and repair-status lanes", async () => {
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    const listenerStart = source.indexOf(
      "unlistenDeputy = await retainListenerUnlessDisposed(",
    );
    const listenerEnd = source.indexOf(
      "unlistenWake = await retainListenerUnlessDisposed(",
      listenerStart,
    );
    const listener = source.slice(listenerStart, listenerEnd);
    expect(listener).toContain(
      "const speechIdentity = deputySpeechIdentity(payload);",
    );
    expect(listener).toContain("identity: speechIdentity,");
    expect(listener).toContain('const retryIdentity = identity.startsWith("repair:")');
    expect(listener).toContain(
      "sharedDeputyAcknowledgementRetrier.acknowledge(\n                      retryIdentity,",
    );
  });

  it("drops a repair item at the final quiet-hours boundary without acknowledging it", async () => {
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    const drainStart = source.indexOf("drainSpeech.current = () => {");
    const drainEnd = source.indexOf("pendingSpokenAcknowledgement.current = next.onSpoken;", drainStart);
    const drain = source.slice(drainStart, drainEnd);
    const quietCheck = drain.indexOf("repairSpeechBlockedByQuietHours(");
    const sendBrief = drain.indexOf("speakNow.current.sendBrief(next.brief)");
    expect(quietCheck).toBeGreaterThan(-1);
    expect(sendBrief).toBeGreaterThan(quietCheck);
    const quietBranch = drain.slice(quietCheck, sendBrief);
    expect(quietBranch).toContain("quietHoursGate.mayInterrupt(new Date(now))");
    expect(quietBranch).toContain("speechQueue.current.finished();");
    expect(quietBranch).toContain("return;");
    expect(quietBranch).not.toContain(
      "pendingSpokenAcknowledgement.current = next.onSpoken",
    );
  });

  it("shares a single queue across mounts", async () => {
    // The bug he reported seven times. `speechQueue` was `useRef(create...())`,
    // so every mount of this hook got its OWN queue — and the hook mounts many
    // times: his log shows "wake word armed" nine times inside one second, and
    // twenty-six on the open before it.
    //
    // Each queue serialised perfectly, which is why six attempts at fixing the
    // queue changed nothing. Every drain line in his log reads `(0 waiting)` —
    // nine queues holding one line each, all speaking at once.
    //
    // Read from the module, so a future `useRef(createSpeechQueue())` fails
    // here rather than in his living room.
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    expect(source).toContain("const speechQueue = useRef(sharedSpeechQueue)");
    // Code lines only — the comment above the declaration quotes the old form
    // on purpose, and matching it would make this test fail on its own
    // explanation.
    const declarations = source
      .split("\n")
      .filter((line) => !line.trim().startsWith("//") && !line.trim().startsWith("*"));
    expect(declarations.some((line) => line.includes("useRef(createSpeechQueue())"))).toBe(
      false,
    );
    // And the singleton is created once, at module scope.
    expect(source).toContain("const sharedSpeechQueue = createSpeechQueue();");
  });

  it("lets exactly one mount own the sockets, listeners and microphone", async () => {
    // The other half: a shared queue stops nine mounts holding nine lines. It
    // does not stop nine mounts each opening a realtime socket and arming the
    // microphone, which is the rest of what that second in his log contains.
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    expect(source).toContain("let runtimeOwner: symbol | null = null;");
    expect(source).toContain("if (runtimeOwner !== null) {");
    // Released on teardown, or the first unmount locks the app out of its own
    // runtime for the rest of the session.
    expect(source).toContain("if (runtimeOwner === claim) runtimeOwner = null;");
  });

  it("never opens the wake-word microphone from startup or a health retry", async () => {
    // A default-input request can wake an iPhone Continuity microphone. App
    // launch and a timer-driven retry are background events, not consent.
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    const startup = source.slice(
      source.indexOf("// Initialize the runtime without opening an input device."),
      source.indexOf("return () => {", source.indexOf("// Initialize the runtime without opening an input device.")),
    );
    expect(startup).toContain("void start().catch");
    expect(startup).not.toContain("armWakeWordWithMicrophoneGrant");

    const retryStart = source.indexOf('if (event.payload === "retry_microphone")');
    const retry = source.slice(
      retryStart,
      source.indexOf("applyVoiceCaptureUiAction(", retryStart),
    );
    expect(retry).toContain("automatic microphone retry suppressed");
    expect(retry).not.toContain("armWakeWordWithMicrophoneGrant");
  });
});

/**
 * The choice that cost the owner three weeks.
 *
 * Every door into a conversation used to open the realtime socket first, so the
 * Eevee he actually talked to was `gpt-realtime` holding the Rust manifest —
 * no browser, no terminal, no files, no web. The Claude cascade behind it had
 * all of that, and every fix that "gave her access to everything" was applied
 * there and never once ran on the path he used. When she said "I don't have
 * access to that", she was telling the truth.
 *
 * None of it was pinned, because the decision lived as four copies of an `if`
 * inside a React hook. That is what these tests exist to prevent: not the
 * ordering, which is one line, but the ordering being unobservable.
 */
describe("openVoiceConversation", () => {
  const recorder = () => {
    const calls: string[] = [];
    const logs: string[] = [];
    return { calls, logs, log: (message: string) => logs.push(message) };
  };

  it("opens the modular local path when it works", async () => {
    const { calls, logs, log } = recorder();

    expect(
      await openVoiceConversation({
        cascade: async () => {
          calls.push("cascade");
          return true;
        },
        log,
      }),
    ).toBe("cascade");
    // Both halves matter. The order proves the brain is preferred; the absence
    // of "socket" proves it is not opened speculatively alongside — two live
    // microphones would be a second listener he never agreed to.
    expect(calls).toEqual(["cascade"]);
    expect(logs).toEqual([]);
  });

  it("closes an existing fallback only after the cascade is ready", async () => {
    const calls: string[] = [];
    const stopSocket = vi.fn(() => calls.push("stop-socket"));

    await expect(openVoiceConversation({
      cascade: async () => {
        calls.push("cascade-ready");
        return true;
      },
      stopSocket,
      log: vi.fn(),
    })).resolves.toBe("cascade");

    expect(calls).toEqual(["cascade-ready", "stop-socket"]);
  });

  it("fails closed when the local path cannot prepare", async () => {
    const stopSocket = vi.fn();

    await expect(openVoiceConversation({
      cascade: async () => false,
      stopSocket,
      log: vi.fn(),
    })).resolves.toBeNull();

    expect(stopSocket).not.toHaveBeenCalled();
  });

  it("prepares Claude silently before transferring microphone ownership", async () => {
    const calls: string[] = [];
    let listensForVoice = false;
    const session = {
      isVoiceActive: () => listensForVoice,
      connect: vi.fn(async (listen = true) => {
        listensForVoice = listen;
        calls.push(listen ? "connect-voice" : "connect-silent");
        return { requestSequence: calls.length, connectionEpoch: calls.length, listensForVoice: listen };
      }),
      isConnectionOwner: vi.fn(() => true),
    };

    await expect(openPreparedCascadeVoice(session, () => calls.push("stop-socket")))
      .resolves.toBe(true);
    expect(calls).toEqual(["connect-silent", "stop-socket", "connect-voice"]);
  });

  it("never opens a large speech-to-speech microphone as fallback", async () => {
    const { calls, log } = recorder();

    expect(
      await openVoiceConversation({
        cascade: async () => {
          calls.push("cascade");
          return false;
        },
        log,
      }),
    ).toBeNull();
    expect(calls).toEqual(["cascade"]);
  });

  it("says so in the log when the local path throws", async () => {
    const { calls, logs, log } = recorder();

    expect(
      await openVoiceConversation({
        cascade: async () => {
          calls.push("cascade");
          throw new Error("gateway is not connected");
        },
        log,
      }),
    ).toBeNull();
    expect(calls).toEqual(["cascade"]);
    expect(logs.some((line) => line.includes("gateway is not connected"))).toBe(true);
  });

  it("reports nothing opened rather than claiming a path it did not take", async () => {
    const { logs, log } = recorder();

    expect(
      await openVoiceConversation({
        cascade: async () => false,
        log,
      }),
    ).toBeNull();
    expect(logs.some((line) => line.includes("microphone remains closed"))).toBe(true);
  });

  it("survives the local path throwing", async () => {
    const { logs, log } = recorder();

    // Raising out of this function would reach the hook's catch and drive the
    // machine into `error`, where the NEXT press fails differently and stays
    // failed — the exact shortcut-is-dead bug summon idempotence was written
    // to fix.
    expect(
      await openVoiceConversation({
        cascade: async () => {
          throw new Error("no gateway");
        },
        log,
      }),
    ).toBeNull();
    expect(logs.some((line) => line.includes("no gateway"))).toBe(true);
  });

  it("serializes simultaneous voice openings", async () => {
    const calls: string[] = [];
    let releaseFirst: (() => void) | undefined;
    const firstReady = new Promise<void>((resolve) => {
      releaseFirst = resolve;
    });
    const first = coordinateVoiceOpening({
      cascade: async () => {
        calls.push("first-start");
        await firstReady;
        calls.push("first-end");
        return true;
      },
      log: vi.fn(),
    });
    const second = coordinateVoiceOpening({
      cascade: async () => {
        calls.push("second-start");
        return true;
      },
      log: vi.fn(),
    });

    await vi.waitFor(() => expect(calls).toEqual(["first-start"]));
    releaseFirst?.();
    await expect(Promise.all([first, second])).resolves.toEqual(["cascade", "cascade"]);
    expect(calls).toEqual(["first-start", "first-end", "second-start"]);
  });

  it("opens proactive speech speaker-only and never promotes the microphone", async () => {
    const connect = vi.fn(async (listenForVoice?: false) => ({
      requestSequence: 1,
      connectionEpoch: 1,
      listensForVoice: listenForVoice ?? false,
    }));
    const session = {
      isVoiceActive: () => false,
      connect,
      isConnectionOwner: () => true,
    };

    await expect(coordinateProactiveSpeech(session, vi.fn())).resolves.toBe(true);
    expect(connect).toHaveBeenCalledExactlyOnceWith(false);
  });

  it("never turns a mute or background action into a microphone start", () => {
    const start = vi.fn();
    const stop = vi.fn();

    // Proactive speech may leave a speaker-only Claude session connected. Its
    // existence is not microphone state, so muting from there is a no-op.
    expect(applyVoiceCaptureUiAction("mute_voice", false, { start, stop })).toBe(true);
    expect(start).not.toHaveBeenCalled();
    expect(stop).not.toHaveBeenCalled();

    // A retry/timer event has no authority to cross the start boundary.
    expect(applyVoiceCaptureUiAction("retry_microphone", false, { start, stop })).toBe(false);
    expect(start).not.toHaveBeenCalled();

    // Only the explicit unmute action may start inactive capture.
    expect(applyVoiceCaptureUiAction("unmute_voice", false, { start, stop })).toBe(true);
    expect(start).toHaveBeenCalledOnce();

    // Muting an actual capture calls only the idempotent stop path.
    start.mockClear();
    expect(applyVoiceCaptureUiAction("mute_voice", true, { start, stop })).toBe(true);
    expect(start).not.toHaveBeenCalled();
    expect(stop).toHaveBeenCalledOnce();
  });

  it("routes runtime briefs and interruption to Claude whenever it is active", () => {
    const cascadeSend = vi.fn(() => true);
    const cascadeInterrupt = vi.fn();
    const socketSend = vi.fn(() => true);
    const socketInterrupt = vi.fn();
    const selected = selectBriefVoiceSurface(
      {
        isActive: () => true,
        sendBrief: cascadeSend,
        interruptCurrentOutput: cascadeInterrupt,
      },
      "listening",
      {
        active: true,
        phase: "listening",
        sendBrief: socketSend,
        interruptSpeech: socketInterrupt,
      },
    );

    expect(selected.path).toBe("cascade");
    expect(selected.sendBrief("status")).toBe(true);
    selected.interrupt();
    expect(cascadeSend).toHaveBeenCalledWith("status");
    expect(cascadeInterrupt).toHaveBeenCalledOnce();
    expect(socketSend).not.toHaveBeenCalled();
    expect(socketInterrupt).not.toHaveBeenCalled();
  });

  it("never opens the legacy realtime microphone from an owner voice door", async () => {
    const source = await import("./useEeveeRuntime?raw").then(
      (module) => module.default as string,
    );
    const code = source
      .split("\n")
      .filter((line) => !line.trim().startsWith("//") && !line.trim().startsWith("*"));
    const starts = code.filter(
      (line) => line.includes("realtimeStarter.current()") || line.includes("realtimeVoice.start()"),
    );
    expect(starts).toEqual([]);
  });
});
