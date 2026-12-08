# EEVEE-VOICE-BENCH

This benchmark has two deliberately separate layers.

1. `manifest.json` runs deterministic control-plane simulations for local
   gating, addressee state, interruption policy, barge-in, and retention.
2. `real_environment.py` evaluates recordings captured in Connor's actual
   rooms and device conditions against `real-environment-schema.json`.

The simulation can prove that playback and uncertainty fail silent. It cannot
prove acoustic accuracy, false-wake rate, or latency in Connor's environment.
Production readiness therefore requires both the simulated receipt and a
stable real-environment receipt. No real recordings currently exist in the
workspace, so that gate remains explicitly incomplete.

The deterministic layer includes the installed local streaming reflex: VAD-
bounded Whisper previews must preserve the same destructive cue across two
hypotheses, Rust must verify Connor plus exact live-room source evidence from
the current PCM, and any immediate interruption uses one expiring backend grant
that the completed turn must consume. Those tests prove fail-closed control and
replay resistance; only the real-environment layer can establish false-
interruption rate and actual response-start latency.

Run the deterministic layer:

```sh
python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-voice/manifest.json \
  --repo-root . \
  --output artifacts/eevee-bench/evidence/voice-simulation.json
```

Real recordings remain local. Their index stores hashes, consent state, source
labels, fixed addressee/speaker policy labels, observed outcomes, and latency
measurements; it does not copy audio into the repository. Two recordings are
required for every one of the 27 scenarios.

Prepare the consent checklist while leaving the microphone completely untouched:

```sh
python3 bench/eevee-voice/prepare_session.py \
  --environment-name "Connor office" \
  --environment-version "room-v1" \
  --runtime-artifact /Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop \
  --recording-root "$HOME/Library/Application Support/com.eevee.desktop/voice-bench/room-v1" \
  --output artifacts/eevee-bench/voice-room-v1-plan.json
```

The generated plan is not a result set and cannot pass the benchmark. It binds
the exact installed executable before any capture; changing that binary makes
the plan fail closed before the microphone can open. Every
expected and observed label remains pending human review, while the plan carries
the fixed policy outcome and safe staging protocol each case must prove. Connor
must explicitly start the session. Cases containing another person remain
blocked on documented consent, and television, video, and music cases remain
blocked on a lawful playback fixture.

Inspect the next case without opening a microphone:

```sh
python3 bench/eevee-voice/capture_session.py status \
  --plan artifacts/eevee-bench/voice-room-v1-plan.json
```

Capture is deliberately one case at a time. The operator first reads the exact
scenario protocol shown by `status`, selects the AVFoundation input-device id,
and then supplies Connor's exact consent token:

```sh
python3 bench/eevee-voice/capture_session.py capture \
  --plan artifacts/eevee-bench/voice-room-v1-plan.json \
  --case-id chair-01 \
  --duration-seconds 15 \
  --input-device 0 \
  --owner-consent CONFIRMED_BY_CONNOR
```

Other-person cases additionally require
`--other-people-consent DOCUMENTED_CONSENT`. Playback cases instead require
`--playback-rights LAWFUL_TEST_FIXTURE`. The runner refuses irrelevant consent
tokens so an attestation cannot be copied blindly between cases.

The capture command writes 16 kHz mono PCM16 WAV locally with mode `0600`,
refuses existing or user-linked targets, hashes the finished recording, and
atomically updates the plan. A failed or malformed recording is removed and
does not become a captured case. It never assigns observed labels and never
emits a passing receipt.

After all 54 cases are captured, export the human-review draft:

```sh
python3 bench/eevee-voice/capture_session.py export-review \
  --plan artifacts/eevee-bench/voice-room-v1-plan.json \
  --output /path/to/voice-room-v1-review.json
```

The draft copies the fixed expected policy and consent provenance but leaves
every observed outcome, ambient-token count, latency, and the environment's
stability decision unresolved. It is intentionally invalid under the results
schema until those fields are reviewed and completed; the evaluator cannot
mistake an exported draft for evidence.

The fixed policy keeps these distinct:

- Connor interrupting E.E.V.E. requires `barge_in_stop` and measures TTS stop
  latency; it is not counted as an E.E.V.E. interruption.
- A justified E.E.V.E. intervention sets `interrupt` and must be rare.
- Thinking aloud, ordinary human conversation, playback, and room noise require
  silence and zero irrelevant cognition tokens.
- Speaker, source, and addressee labels use the same values as the Rust runtime.

The desktop runtime also has an explicit other-person consent session. It is
default-deny, requires separate owner and other-person confirmation, lasts from
one minute to two hours, and never opens a microphone. Only positively
classified `live_room` speech may use it. A transcript retained under a
playback, phone/system-audio, unknown, or less-than-exact live-room verdict
remains local provenance and is never copied into a later cognition request.
Withdrawal or expiry immediately
purges ordinary other-person context; unknown and playback audio cannot borrow
the consent. With active consent, a later verified Connor invitation can supply
the preceding human conversation with `connor` and `other_person` provenance
preserved.

## Measure before owner review

Copy `acceptance.template.json` to a session-specific file and leave it
unreviewed. Then run:

```sh
python3 bench/eevee-voice/real_environment.py \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/room-acceptance.json \
  --output artifacts/eevee-bench/evidence/stable_real_environment_voice.json
```

The unreviewed run intentionally exits nonzero and writes only
`stable_real_environment_voice.metrics.json`. It cannot emit a passing receipt.
The evaluator does not invent acoustic or latency thresholds.

Connor must review the recordings, consent and playback provenance, labels,
recording-set digest, measured error rates, and latency distributions. Only
then may the acceptance file be changed to `status: reviewed`, bound to the
exact recording-set digest, given a positive review timestamp, and marked
`reviewed_by_owner: true`. The ambient-token limit remains structurally fixed
at zero. Run the evaluator again with a fresh output path after that review.

Receipt paths are immutable: the evaluator refuses to reuse an existing target,
so an old pass cannot be mistaken for a new calibration. The reviewed receipt
also binds the exact hashes of the installed executable, current suite
contract, evaluator, and voice runtime sources. Any later binary or
implementation drift invalidates it and requires a fresh owner-reviewed
real-room run. It becomes EEVEE-BENCH evidence only;
generating it does not silently reconfigure or deploy the installed application.

## Derive the local audio-source operating point

Once the room results and their hash-bound acceptance have been reviewed, the
same recordings can derive the replaceable local source classifier. This is a
runtime-layer calibration, not model training. The tool evaluates multiple
20-millisecond-aligned windows, requires leave-one-recording-out separation for
`live_room`, `television`, `video_playback`, and `music`, and selects the
shortest window for which it and every longer tested window pass.

```sh
python3 bench/eevee-voice/source_calibration.py derive \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/reviewed-room-acceptance.json \
  --output /path/to/voice-source-calibration.draft.json \
  --evidence-output /path/to/voice-source-calibration.evidence.json
```

If the acoustic classes are not separable, the command writes diagnosis
evidence and emits no calibration draft. It never guesses thresholds. A
successful derivation is still `unreviewed` and cannot load in the desktop.
After Connor inspects the per-recording held-out results, the explicit review
step recomputes the complete derivation and rejects any changed recording,
acceptance, evidence, or draft:

```sh
python3 bench/eevee-voice/source_calibration.py review \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/reviewed-room-acceptance.json \
  --draft /path/to/voice-source-calibration.draft.json \
  --evidence /path/to/voice-source-calibration.evidence.json \
  --owner-confirmation REVIEWED_BY_CONNOR \
  --output /path/to/voice-source-calibration.reviewed.json
```

Both outputs are immutable owner-only files. The calibration tool deliberately
refuses the installed runtime path during derivation and review, so neither step
doubles as deployment. Installation is a third, separately confirmed action:

```sh
python3 bench/eevee-voice/source_calibration.py install \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/reviewed-room-acceptance.json \
  --reviewed /path/to/voice-source-calibration.reviewed.json \
  --evidence /path/to/voice-source-calibration.evidence.json \
  --owner-confirmation INSTALL_REVIEWED_SOURCE_CALIBRATION
```

Installation recomputes the full derivation, rejects any changed input, and
atomically installs or rotates only the owner-only runtime receipt at the fixed
desktop path. It does not start, stop, restart, or deploy the desktop app. The
desktop continues to return `unknown` until that separately installed receipt
passes the runtime's ownership, link-count, hash-binding, class, margin, and
duration checks and the app is deliberately restarted.

## Derive the interruption operating point

Interruption policy has a separate evidence contract because acoustic labels do
not establish social thresholds. Each trial in
`interruption-calibration-schema.json` references a reviewed recording case,
the hash of its local observation receipt, the six raw scoring signals, the
participation context, measured recency or micro-response age where applicable,
and the fixed expected action. The contract requires two independent replicates
of all 13 interruption scenarios, both pause states for soft interruption,
suppression and expiry for recent-interruption penalties, suppression and
release for micro-responses, and positive and negative barge-in trials.

```sh
python3 bench/eevee-voice/interruption_calibration.py derive \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/reviewed-room-acceptance.json \
  --trials /path/to/reviewed-interruption-trials.json \
  --output /path/to/interruption-calibration.draft.json \
  --evidence-output /path/to/interruption-calibration.evidence.json
```

The tool tests every normalized positive six-factor weight composition at
five-point resolution, derives monotonic action thresholds from measured tiers,
and requires leave-one-replicate-out success. It then derives the minimum
observed recency window and penalty, the minimum observed micro-response
cooldown, and the highest barge-in confidence that preserves every reviewed
Connor positive while rejecting every reviewed negative. Any trial error means
no draft. The search space is fixed; none of its selected values are hardcoded
production defaults.

Review recomputes the room, acceptance, trial-set digest, exhaustive search,
predictions, and derivation hash before accepting Connor's exact confirmation:

```sh
python3 bench/eevee-voice/interruption_calibration.py review \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/reviewed-room-acceptance.json \
  --trials /path/to/reviewed-interruption-trials.json \
  --draft /path/to/interruption-calibration.draft.json \
  --evidence /path/to/interruption-calibration.evidence.json \
  --owner-confirmation REVIEWED_BY_CONNOR \
  --output /path/to/interruption-calibration.reviewed.json
```

Installation is a third action with a different exact confirmation:

```sh
python3 bench/eevee-voice/interruption_calibration.py install \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/reviewed-room-acceptance.json \
  --trials /path/to/reviewed-interruption-trials.json \
  --reviewed /path/to/interruption-calibration.reviewed.json \
  --evidence /path/to/interruption-calibration.evidence.json \
  --owner-confirmation INSTALL_REVIEWED_INTERRUPTION_CALIBRATION
```

Installation atomically rotates only the owner-only interruption receipt. It
never records audio, restarts the app, deploys a checkpoint, or turns simulation
into a production claim. Until reviewed real-room evidence is separately
installed and the app is deliberately restarted, the reflex remains silent.

## Verification

```sh
python3 -m unittest discover \
  -s bench/eevee-voice/tests \
  -p 'test_*.py' -v

python3 bench/eevee-bench/run.py \
  --manifest bench/eevee-bench/manifest.json validate
```
