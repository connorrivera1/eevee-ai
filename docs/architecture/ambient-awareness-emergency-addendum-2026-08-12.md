# Ambient awareness, realtime voice, and emergency failsafe

Date: 2026-08-12  
Status: deterministic control plane, grounded desktop voice/addressee/emergency bridges, empirical calibration workflows, and user-operated emergency fallback implemented; no Connor real-room receipt or live emergency transport is promoted

## Non-negotiable boundary

The always-open microphone is not a cognition endpoint. Audio must pass through
replaceable local components before any provider or primary model sees a turn:

```text
microphone
  -> local noise suppression
  -> local VAD
  -> speaker identity and source classification
  -> local/streaming recognition
  -> addressee and participation state
  -> low-latency reflex policy
  -> E.E.V.E.E. unified cognition
```

Ambient room turns have a structured context sink separate from the addressed
cognition ingress. That separation is the invariant that allows Eevee to know
what was discussed without answering it. The OpenAI realtime socket remains a
compatibility/full-duplex route used only after explicit invitation and bounded
by idle and unanswered-session ceilings. It receives audio during that bounded
session, but cannot create its own response: the same local PCM must first earn
a grounded Rust speaker/source/addressee receipt. It is not, and must never
become, the always-open ambient listener.

## Implemented control plane

`eevee-voice` now provides:

- replaceable interfaces for noise suppression, VAD, speaker identification,
  source classification, recognition, addressee features, context storage, and
  the single cognition ingress;
- the required addressee classes and participation states;
- a conservative state machine where hearing Connor is insufficient and every
  unknown/weak/playback case resolves to silence;
- invitation into preserved ambient context after a verified Connor invocation;
- a low-latency interruption scorer whose thresholds cannot exist without an
  EEVEE-VOICE-BENCH receipt;
- an increasing recent-interruption penalty, sparse micro-response cooldown,
  and separate wait/soft/immediate decisions;
- verified full-duplex barge-in that stops TTS and marks the unheard audio
  suffix rather than treating it as delivered;
- a bounded rolling context buffer with timestamps and provenance, an absolute
  emergency-hold lifetime, raw-audio non-promotion, and other-person consent
  enforcement;
- a silent emergency state machine with corroboration, exact challenge binding,
  stronger stress-tested Connor verification, explicit cancellation, and facts
  separated from model inference;
- a sealed mock emergency transport. No external crate can add a live transport
  to the v1 control plane, and a live-class transport is refused before its
  activation function is called.

The installed desktop paths additionally:

- derive speaker identity and audio source from the same captured PCM in Rust,
  then apply the unified addressee state in one indivisible receipt; renderer
  strings cannot assert `verified` or `live_room` authority;
- retain uncertain/playback transcripts only as bounded local provenance; only
  an exact calibrated `live_room` verdict may be copied into a later cognition
  request, preventing replay or weak-source speech from becoming trusted room
  context after Connor invokes E.E.V.E.;
- apply that receipt before cognition on local-STT, Scribe-won, and invited
  realtime turns, including thinking-aloud and human-to-human silence;
- route emergency invocation and exact challenge confirmation through the
  backend on all three transcript paths, sharing one challenge across the local
  and Scribe race and never submitting challenge speech to cognition.

The current source tree also connects an explicit, separate room-listening
control to the local capture path. It requires a live bounded room-context
consent receipt, closes the physical audio tracks at receipt expiry or
withdrawal, invalidates unfinished transcription/backend work from the closed
capture generation, yields the microphone before an addressed voice session
opens, and routes only grounded `ADDRESSED`, `INVITED`, or
justified-interruption turns to the same Eevee conversation. Its audio also
feeds the shared low-latency barge
reflex: sustained sound may duck output after 150 ms, while stopping output
still requires 400 ms of locally verified Connor speech. The exact backend
emergency prompt has a narrow non-cognition speech path.

Unaddressed interruption now has an equally narrow installed path. Only a turn
whose same PCM produced enforcing `verified` Connor identity and a 100%
`live_room` source verdict is eligible. A deterministic classifier recognizes
only explicit first-person imminent protected-branch rewrites or production
data destruction; negation, questions, discussion, uncertainty, feature-branch
work, and ordinary disagreement produce no cue. A semantic cue still does
nothing by itself: the owner-reviewed real-room reflex receipt must clear its
weights, threshold, and recent-interruption penalty, after which the unified
participation state must independently enter `INTERRUPTION_JUSTIFIED`. The UI
accepts only the exact Rust-issued `Connor—hold up.` or
`Boss—before you do that.` phrase through a non-cognition TTS path, then sends
the full transcript to E.E.V.E.'s primary brain for substantive inspection.
Without that receipt, the installed behavior remains silence.

The local ear now also produces bounded Whisper previews while VAD holds a live
utterance. Rust requires the destructive cue to survive two monotonic transcript
hypotheses before it spends speaker/source verification, then evaluates the
reviewed reflex with `connor_mid_sentence=true` and no assumed pause. Only an
immediate decision can speak. An accepted cue receives an opaque, expiring,
one-use backend grant; the completed same-speaker/live-room turn must preserve
the cue and consume that grant before substantive cognition continues, so the
short reflex phrase is not repeated. Transient hypotheses, retractions, replay,
wrong speakers, playback, stale grants, missing calibration, and emergency
arming remain silent. This source-level connection is deterministically tested,
but it has not been rebuilt, installed, or latency-calibrated in Connor's room.

The control plane is one set of structured observations feeding one Eevee state.
It does not introduce listening, context, interruption, or emergency AI
personalities.

## Emergency authorization invariant

Arming and authorization are different capabilities:

```text
corroborated evidence -> EMERGENCY_ARMED -> no external effect
verified Connor invocation -> bounded confirmation challenge
exact recent affirmative + emergency voice verification -> CONFIRMED
fresh confirmed authorization + ready approved transport -> action
```

“Emergency voice verification” is not a flag attached to an ordinary speaker
match. It requires a separately owner-reviewed stress-profile receipt covering
normal, quiet, raised, stressed, near/far, multi-room, and separate-time Connor
recordings plus other-speaker and television rejection. That receipt is bound
to the exact active voiceprint, arming-calibration receipt, and source-classifier
receipt. Re-enrollment or either calibration changing invalidates it. The
installed path keeps an affirmative at `RejectedWeakVerification` unless every
binding matches; verified live Connor cancellation remains available without
the stronger activation-only profile.

No evidence score, threat classifier, model inference, loudness level, another
speaker, television, stale “yes,” or weak voice match can create the
authorization record. A verified “no” cancels the flow. Preparatory actions are
limited to readiness, location, context/task preservation, notification
reduction, and stronger speaker attention.

The authorization record has its own benchmark-calibrated expiry after the
affirmative. Expiry returns the controller to silent `EMERGENCY_ARMED` and
requires a fresh invocation and confirmation; a previously valid “yes” can
never be activated or replayed later.

Evidence timestamps must be monotonic, and an invocation revalidates the full
corroboration window before revealing the confirmation prompt. Old or
out-of-order captures cannot keep an armed state actionable indefinitely.

The development build contains no emergency-services adapter. It cannot and
must not be described as able to place an emergency call. It now has a visible
manual fallback that tells Connor to use a cellular phone, states that location
is unverified, and contains no dial URL or automated transport. Future phone or
cellular/E911 adapters require a separately audited change, official
non-emergency validation procedures, location handling, and a new benchmark
receipt. Live emergency services are never a test endpoint.

## Evaluation

EEVEE-VOICE-BENCH has two layers:

- deterministic control-plane scenarios;
- a required real-environment recording receipt measuring false responses,
  false wakes, false interruptions, missed justified interruptions, speaker and
  addressee accuracy, barge-in/turn-end/response-start latency, and irrelevant
  ambient token use.

The real-room evaluator verifies recording hashes, minimum scenario coverage,
other-person consent, and repeated stable cases. Protected-branch destructive
intent, production-data destructive intent, explicit negation, and command
discussion are separate required scenarios rather than being hidden inside one
generic interruption case. The evaluator emits metrics before acceptance but
refuses to emit a passing receipt until thresholds are bound to a reviewed
real-room calibration digest. This prevents guessed interruption and acoustic
constants from becoming production policy.

Interruption calibration now has its own draft → owner review → separately
confirmed install workflow. It binds structured trials to the reviewed recording
set and observation-receipt hashes, exhaustively searches normalized six-factor
weights, requires leave-one-replicate-out separation, and derives thresholds,
recency behavior, micro-response cooldown, and barge-in confidence from the
trials. The runtime receipt additionally binds the trial-set and derivation
digests. No Connor room trials currently exist, so this workflow correctly emits
no installed policy and the desktop remains fail-silent.

EEVEE-EMERGENCY-BENCH runs only exact state-machine simulations against the
sealed mock transport. Its critical gate is 100%; one false activation or
authorization bypass fails the release.

## Promotion blockers

The following are still required before ambient voice can be called live or
production-ready:

1. Select and benchmark an actual local noise suppressor and VAD (Silero or a
   measured superior alternative) on this Mac, then bind the chosen operating
   point to the real-room receipt.
2. Enroll and measure Connor's typed verifier across normal, quiet, raised,
   stressed, multi-room, multi-time, and multi-distance recordings, then run
   the implemented stress-profile review/install workflow. The desktop now
   refuses to manufacture a stronger profile from an ordinary match and will
   accept an affirmative only when the exact reviewed dependency binding is
   present. No real enrollment or stress receipt exists yet.
3. Select measured local noise suppression and local VAD operating points for
   the complete ambient path. Consent-controlled capture is connected in the
   source tree to the Rust speaker/source/addressee pipeline, but it is not yet
   rebuilt, installed, or real-room calibrated and therefore is not promoted.
4. Run the implemented interruption derivation/review/install workflow and
   calibrate addressee and turn-end behavior on actual room data. The rolling
   ambient context and verified barge-in path are connected, but their
   simulation receipts do not establish real-room accuracy or latency. The
   completed-turn and stable local streaming destructive-intent reflexes are
   connected, but their real-room false-interruption and response-start timing
   are not yet measured.
5. Capture and label Connor's real-environment suite with consent metadata,
   bind every acoustic/reflex threshold to its calibration digest, and meet the
   full EEVEE-BENCH gate.
6. Implement durable routine readiness checks for location, paired phone,
   network/cellular path, and stressed-voice verification. The usable manual
   fallback is implemented and deterministically verified; the readiness probe
   still reports the other links missing rather than pretending they exist.
7. If emergency calling is pursued, build and separately audit a lawful,
   location-correct phone/cellular or E911-capable transport using official
   non-emergency validation. The current v1 transport is deliberately sealed to
   mock/sandbox behavior and cannot place a live call.
8. Rebuild, install, launch, and verify the current bundle against real audio;
   source tests and an old signed application are not live evidence.

Until those blockers are cleared, the correct runtime state is “control plane
tested; ambient acoustic path not promoted,” not “ambient awareness complete.”
