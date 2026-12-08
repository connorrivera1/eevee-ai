import {
  LocalTranscription,
  type LocalTranscriptionOptions,
} from "./localTranscription";
import {
  connectLocalMicrophone,
  type ScribeHandle,
  type ScribeHandlers,
} from "./hermesVoice";

export type AmbientListeningPhase = "off" | "starting" | "listening" | "error";

export interface AmbientListeningSnapshot {
  phase: AmbientListeningPhase;
  expiresAtUnixMs: number | null;
  error: string | null;
}

interface AmbientTranscriber {
  start(): void;
  stop(): void;
  observe(pcm: ArrayBuffer, rms: number): void;
}

export interface AmbientListeningOptions {
  invoke: <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
  /** Only turns already authorized by the ambient participation gate arrive here. */
  onAddressedTurn: (text: string) => void | Promise<void>;
  /** The backend-issued canonical emergency challenge; never model-authored. */
  onEmergencyPrompt: (prompt: string) => void | Promise<void>;
  /** Exact low-latency reflex phrase; returns whether the local mouth accepted it. */
  onInterruptionPrompt: (prompt: string) => boolean;
  /** Low-latency reflex feed; never a transcript or cognition ingress. */
  onInputChunk?: (pcm: ArrayBuffer, rms: number) => void;
  onState: (snapshot: AmbientListeningSnapshot) => void;
  log?: (message: string) => void;
  now?: () => number;
}

export interface AmbientListeningDependencies {
  connectMicrophone: (handlers: ScribeHandlers) => ScribeHandle;
  createTranscriber: (options: LocalTranscriptionOptions) => AmbientTranscriber;
  setTimer: (callback: () => void, delayMs: number) => number;
  clearTimer: (timer: number) => void;
}

const defaultDependencies: AmbientListeningDependencies = {
  connectMicrophone: (handlers) => connectLocalMicrophone(handlers),
  createTranscriber: (options) => new LocalTranscription(options),
  setTimer: (callback, delayMs) => window.setTimeout(callback, delayMs),
  clearTimer: (timer) => window.clearTimeout(timer),
};

/** Must match the grounded awareness state's addressed-session window. */
export const AMBIENT_PARTICIPATION_WINDOW_MS = 90_000;

function safeMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * Consent-bounded, local ambient capture.
 *
 * This owns only the microphone and local turn pipeline. It has no assistant
 * personality and cannot decide to answer: `LocalTranscription` hands a turn
 * to `onAddressedTurn` only after speaker, source, addressee, interruption and
 * emergency gates have accepted it. Consent expiry closes the physical audio
 * tracks even when the settings surface is no longer mounted.
 */
export class AmbientListeningController {
  private readonly dependencies: AmbientListeningDependencies;
  private epoch = 0;
  private handle?: ScribeHandle;
  private transcriber?: AmbientTranscriber;
  private expiryTimer?: number;
  private participationTimer?: number;
  private participating = false;
  private snapshot: AmbientListeningSnapshot = {
    phase: "off",
    expiresAtUnixMs: null,
    error: null,
  };

  constructor(
    private readonly options: AmbientListeningOptions,
    dependencies: Partial<AmbientListeningDependencies> = {},
  ) {
    this.dependencies = { ...defaultDependencies, ...dependencies };
  }

  current(): AmbientListeningSnapshot {
    return { ...this.snapshot };
  }

  isEngaged(): boolean {
    return this.snapshot.phase === "starting" || this.snapshot.phase === "listening";
  }

  /** Start only against a currently active, time-bounded consent receipt. */
  start(expiresAtUnixMs: number): boolean {
    const now = (this.options.now ?? Date.now)();
    if (!Number.isFinite(expiresAtUnixMs) || expiresAtUnixMs <= now) {
      this.fail("Room-context consent is absent or expired.");
      return false;
    }

    if (this.isEngaged()) {
      this.armExpiry(expiresAtUnixMs, now);
      this.publish({ ...this.snapshot, expiresAtUnixMs, error: null });
      return true;
    }

    const epoch = ++this.epoch;
    this.publish({ phase: "starting", expiresAtUnixMs, error: null });
    this.armExpiry(expiresAtUnixMs, now);

    const transcriber = this.dependencies.createTranscriber({
      invoke: this.options.invoke,
      onCommitted: (text) => {
        if (epoch !== this.epoch) return;
        // The grounded gate has just classified this as ADDRESSED, INVITED or
        // INTERRUPTION_JUSTIFIED. Keep the next natural follow-up eligible for
        // the same backend exchange window; the addressee state still lets a
        // human dialogue or clear thinking-aloud turn take the room back.
        this.participating = true;
        this.armParticipationWindow(epoch);
        void Promise.resolve()
          .then(() => this.options.onAddressedTurn(text))
          .catch((error) => {
            this.log(`ambient addressed turn could not be delivered: ${safeMessage(error)}`);
          });
      },
      log: (message) => this.log(message),
      // Ambient hearing is observe-only. The transcript itself must explicitly
      // invoke Eevee, or the interruption controller must justify a response.
      isExplicitlyInvited: () => this.participating,
      onEmergencyPrompt: (prompt) => {
        if (epoch !== this.epoch) return;
        void Promise.resolve()
          .then(() => this.options.onEmergencyPrompt(prompt))
          .catch((error) => {
            if (epoch !== this.epoch) return;
            this.fail(
              `Emergency confirmation prompt could not be delivered: ${safeMessage(error)}`,
            );
          });
      },
      onInterruptionPrompt: (prompt) => {
        if (epoch !== this.epoch) return false;
        try {
          return this.options.onInterruptionPrompt(prompt) === true;
        } catch (error) {
          this.log(`ambient interruption prompt was refused: ${safeMessage(error)}`);
          return false;
        }
      },
      streamingInterruptionEnabled: true,
      onEmergencyState: (receipt) => {
        this.log(
          `ambient emergency state ${receipt.state}; action_ready=${receipt.action_ready}; `
          + `external_action=${receipt.external_action_performed}`,
        );
      },
      now: this.options.now,
    });
    this.transcriber = transcriber;
    transcriber.start();

    const handleRef: { current?: ScribeHandle } = {};
    const handle = this.dependencies.connectMicrophone({
      onStarted: () => {
        if (epoch !== this.epoch) {
          // An asynchronous stale start still owns an assigned track and must
          // release it. A synchronous error is closed by `fail()` (or by the
          // post-connect epoch check below), so do not close that handle twice.
          const staleHandle = handleRef.current;
          if (staleHandle && this.handle === staleHandle) {
            this.handle = undefined;
            staleHandle.close();
          }
          return;
        }
        this.publish({ phase: "listening", expiresAtUnixMs, error: null });
      },
      onPartial: () => undefined,
      onCommitted: () => undefined,
      onInputLevel: () => undefined,
      onInputChunk: (pcm, rms) => {
        if (epoch !== this.epoch) return;
        transcriber.observe(pcm, rms);
        try {
          this.options.onInputChunk?.(pcm, rms);
        } catch (error) {
          this.log(`ambient barge reflex input failed: ${safeMessage(error)}`);
        }
      },
      onError: (message) => {
        if (epoch !== this.epoch) return;
        this.fail(message || "The ambient microphone could not start.");
      },
      onClose: () => {
        if (epoch !== this.epoch) return;
        this.fail("The ambient microphone closed unexpectedly.");
      },
    });
    handleRef.current = handle;
    if (epoch !== this.epoch) {
      handle.close();
      return false;
    }
    this.handle = handle;
    return true;
  }

  stop(reason = "ambient listening stopped"): void {
    if (!this.isEngaged() && this.snapshot.phase !== "error") return;
    this.epoch += 1;
    this.clearExpiry();
    this.clearParticipation();
    const handle = this.handle;
    const transcriber = this.transcriber;
    this.handle = undefined;
    this.transcriber = undefined;
    transcriber?.stop();
    handle?.close();
    this.publish({ phase: "off", expiresAtUnixMs: null, error: null });
    this.log(reason);
  }

  private fail(message: string): void {
    this.epoch += 1;
    this.clearExpiry();
    this.clearParticipation();
    const handle = this.handle;
    const transcriber = this.transcriber;
    this.handle = undefined;
    this.transcriber = undefined;
    transcriber?.stop();
    handle?.close();
    this.publish({ phase: "error", expiresAtUnixMs: null, error: message });
    this.log(message);
  }

  private armExpiry(expiresAtUnixMs: number, now: number): void {
    this.clearExpiry();
    this.expiryTimer = this.dependencies.setTimer(() => {
      this.expiryTimer = undefined;
      this.stop("ambient listening stopped when consent expired");
    }, Math.max(0, expiresAtUnixMs - now));
  }

  private clearExpiry(): void {
    if (this.expiryTimer !== undefined) this.dependencies.clearTimer(this.expiryTimer);
    this.expiryTimer = undefined;
  }

  private armParticipationWindow(epoch: number): void {
    this.clearParticipation();
    this.participating = true;
    this.participationTimer = this.dependencies.setTimer(() => {
      this.participationTimer = undefined;
      if (epoch === this.epoch) this.participating = false;
    }, AMBIENT_PARTICIPATION_WINDOW_MS);
  }

  private clearParticipation(): void {
    if (this.participationTimer !== undefined) {
      this.dependencies.clearTimer(this.participationTimer);
    }
    this.participationTimer = undefined;
    this.participating = false;
  }

  private publish(snapshot: AmbientListeningSnapshot): void {
    this.snapshot = snapshot;
    this.options.onState({ ...snapshot });
  }

  private log(message: string): void {
    this.options.log?.(message);
  }
}
