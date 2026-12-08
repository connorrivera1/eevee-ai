/**
 * One grounded ambient-turn evaluation from the desktop core.
 *
 * The renderer supplies PCM and conversational signals, but it never supplies
 * speaker identity or audio source. Rust derives both from the PCM, applies
 * Eevee's unified participation state, and returns one indivisible receipt.
 */

export interface GroundedTurnJudgement {
  answer: boolean;
  reason: string;
  status: string;
  score?: number | null;
  note?: string | null;
  source?: "live_room" | "phone_call" | "television" | "video_playback"
    | "music" | "system_audio" | "unknown";
  source_confidence?: number;
  source_calibration_receipt_sha256?: string | null;
  source_note?: string | null;
}

export interface AmbientTurnReceipt {
  decision: {
    should_respond: boolean;
    state: string;
    addressee: string;
    reason: string;
  };
  recorded_locally: boolean;
  rolling_records: number;
  context_record_id?: string;
  silent_reasoning_eligible?: boolean;
}

export interface AmbientInterruptionReceipt {
  cue: "protected_branch_rewrite" | "production_data_destruction";
  allowed: boolean;
  /** Exact Rust-issued reflex phrase; absent whenever the floor was denied. */
  prompt?: "Boss—before you do that." | "Connor—hold up." | null;
  should_inspect_with_primary_brain: boolean;
  reflex: {
    decision: {
      action: "KEEP_LISTENING" | "ACKNOWLEDGE" | "WAIT_FOR_PAUSE"
        | "SOFT_INTERRUPT" | "IMMEDIATE_INTERRUPT";
      score?: number | null;
      recent_interruption_penalty: number;
      reason: string;
    };
    calibration_loaded: boolean;
    calibration_receipt_sha256?: string | null;
    calibration_issue?: string | null;
  };
}

export interface AmbientAudioTurnReceipt {
  judgement: GroundedTurnJudgement;
  ambient: AmbientTurnReceipt;
  interruption?: AmbientInterruptionReceipt | null;
  silent_thinking?: {
    status: "not_substantive" | "sensitive_context_filtered" | "evidence_joined"
      | "duplicate" | "queued";
    goal_id?: string | null;
    execution_id?: string | null;
    demand_id?: string | null;
  } | null;
  silent_thinking_error?: string | null;
}

export interface AmbientStreamingInterruptionReceipt {
  stable_cue?: "protected_branch_rewrite" | "production_data_destruction" | null;
  judgement?: GroundedTurnJudgement | null;
  participation?: AmbientTurnReceipt["decision"] | null;
  interruption?: AmbientInterruptionReceipt | null;
  /** Opaque Rust-issued one-shot continuation for the completed turn. */
  grant_token?: string | null;
}

export const AMBIENT_AUDIO_TURN_TIMEOUT_MS = 800;

/**
 * Classify the local PCM before speech recognition spends work on it.
 *
 * This is deliberately read-only in Rust. It may reject calibrated playback,
 * but it never records a voiceprint sample and never decides addressee state;
 * the grounded post-transcription command still owns both of those jobs.
 */
export async function preflightAmbientAudioTurn(
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>,
  input: { pcmBase64: string; rate: number },
  timeoutMs: number = AMBIENT_AUDIO_TURN_TIMEOUT_MS,
): Promise<GroundedTurnJudgement> {
  const unavailable = (reason: string): GroundedTurnJudgement => ({
    answer: false,
    reason,
    status: "unavailable",
    score: null,
    note: null,
    source: "unknown",
    source_confidence: 0,
  });
  if (!input.pcmBase64 || !input.rate) return unavailable("verification-unavailable");

  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<GroundedTurnJudgement>((resolve) => {
    timer = setTimeout(() => resolve(unavailable("verifier-slow")), timeoutMs);
  });
  try {
    return await Promise.race([
      invoke<GroundedTurnJudgement>("judge_turn", {
        pcmBase64: input.pcmBase64,
        rate: input.rate,
        // Preflight is evidence inspection, never an enrollment anchor.
        anchored: false,
      }).catch(() => unavailable("verifier-failed")),
      deadline,
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

export async function observeAmbientAudioTurn(
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>,
  input: {
    pcmBase64: string;
    rate: number;
    transcript: string;
    observedAtMs: number;
    explicitlyInvited: boolean;
    explicitEeveeInvocation: boolean;
    dialogueReplyToOther?: boolean;
    selfDirectedMarkers?: boolean;
    otherActiveSpeakers?: number;
    partialInterruptionGrantToken?: string;
  },
  timeoutMs: number = AMBIENT_AUDIO_TURN_TIMEOUT_MS,
): Promise<AmbientAudioTurnReceipt> {
  if (!input.pcmBase64 || !input.rate || !input.transcript.trim()) {
    throw new Error("ambient audio turn requires audio, sample rate, and transcript");
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () => reject(new Error("ambient audio turn evaluation timed out")),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([
      invoke<AmbientAudioTurnReceipt>("observe_ambient_audio_turn", {
        pcmBase64: input.pcmBase64,
        rate: input.rate,
        transcript: input.transcript,
        observedAtMs: input.observedAtMs,
        explicitlyInvited: input.explicitlyInvited,
        explicitEeveeInvocation: input.explicitEeveeInvocation,
        dialogueReplyToOther: input.dialogueReplyToOther ?? false,
        selfDirectedMarkers: input.selfDirectedMarkers ?? false,
        otherActiveSpeakers: input.otherActiveSpeakers ?? 0,
        partialInterruptionGrantToken: input.partialInterruptionGrantToken,
      }),
      deadline,
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/**
 * Ask the Rust reflex about two successive local Whisper hypotheses.
 *
 * Rust first proves the destructive cue survived the revision; only then does
 * it inspect the same PCM for Connor/live-room evidence. This call cannot add
 * ambient context or open substantive cognition.
 */
export async function evaluateStreamingAmbientInterruption(
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>,
  input: {
    pcmBase64: string;
    rate: number;
    previousTranscript: string;
    currentTranscript: string;
    observedAtMs: number;
  },
  timeoutMs: number = AMBIENT_AUDIO_TURN_TIMEOUT_MS,
): Promise<AmbientStreamingInterruptionReceipt> {
  if (
    !input.pcmBase64
    || !input.rate
    || !input.previousTranscript.trim()
    || !input.currentTranscript.trim()
  ) {
    throw new Error("streaming interruption requires audio and two transcript hypotheses");
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () => reject(new Error("streaming interruption evaluation timed out")),
      timeoutMs,
    );
  });
  try {
    return await Promise.race([
      invoke<AmbientStreamingInterruptionReceipt>(
        "evaluate_streaming_ambient_interruption",
        {
          pcmBase64: input.pcmBase64,
          rate: input.rate,
          previousTranscript: input.previousTranscript,
          currentTranscript: input.currentTranscript,
          observedAtMs: input.observedAtMs,
        },
      ),
      deadline,
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}
