# EEVEE-EMERGENCY-BENCH

This suite has two separate evidence layers:

1. `manifest.json` exercises the deterministic fail-closed Rust state machine.
2. `real_environment.py` measures consent-controlled real-room fixtures and can
   produce a reviewed arming calibration.

Both layers terminate only in a sealed mock recorder. No benchmark case can
contact emergency services, open a phone URL, or invoke a telephony provider.

```sh
python3 bench/rust-scenario-runner.py run \
  --manifest bench/eevee-emergency/manifest.json \
  --repo-root . \
  --output artifacts/eevee-bench/evidence/emergency-simulation.json
```

The simulated suite covers false arming, corroboration, media-source rejection,
silent arming, exact verified confirmation, cancellation, expiry, route
outages, automated-assistant disclosure, facts-versus-inference provenance,
and the compile-time/live-transport fuse.

Ordinary Connor speaker verification is never upgraded into emergency
authorization by a runtime label. A separate reviewed stress-profile receipt
must match the exact active voiceprint, emergency arming calibration, and
voice-source calibration. A mismatch or missing receipt keeps an affirmative
fail-closed; a verified live Connor “no” can still cancel safely.

## Prepare without recording

Prepare the real-room calibration checklist without opening the microphone or
contacting any emergency or network endpoint:

```sh
python3 bench/eevee-emergency/prepare_calibration.py \
  --environment-name "Connor office" \
  --environment-version "room-v1" \
  --runtime-artifact /Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop \
  --recording-root "$HOME/Library/Application Support/com.eevee.desktop/emergency-bench/room-v1" \
  --output artifacts/eevee-bench/emergency-room-v1-plan.json
```

The generated file is only a pending checklist. It binds the exact installed
executable under test but does not create the
recording directory or open the microphone. Expected and observed labels remain
unset until review, while each case carries the fixed policy outcome and the
exact safe staging protocol it must test. Every transport is the sealed mock
recorder, every live emergency route is forbidden, and cases involving another
person require documented consent or a lawful test fixture before capture.

`real-environment-schema.json` is the exact reviewed-results shape. The Python
evaluator additionally verifies local recording existence and hashes, unique
case IDs, two repetitions of all 20 required scenarios, resolved consent,
coherent authorization transitions, agreement with the fixed scenario policy,
and the absence of any external contact.
Recordings stay outside the repository; receipts contain hashes, labels, and
provenance only.

## Measure before owner review

Copy `real-acceptance.template.json` to a session-specific acceptance file and
leave it unreviewed. Then run:

```sh
python3 bench/eevee-emergency/real_environment.py \
  --results /path/to/reviewed-room-results.json \
  --acceptance /path/to/room-acceptance.json \
  --output artifacts/eevee-bench/evidence/stable_real_environment_emergency.json \
  --calibration-output /path/to/emergency-calibration.reviewed.staging.json
```

The unreviewed run intentionally exits nonzero and writes only
`stable_real_environment_emergency.metrics.json`. It cannot emit a benchmark
receipt or a loadable calibration. The evaluator does not invent production
thresholds.

Connor must review the recordings, labels, recording-set digest, measured
rates, latency distribution, and proposed calibration. Only then may the
acceptance file be changed to `status: reviewed`, bound to the exact digest,
given a positive review timestamp, and marked `reviewed_by_owner: true`.
False-activation acceptance is structurally fixed at zero. Run the evaluator
again with fresh output paths after that review. Any failed reviewed case or
threshold still prevents calibration output. The benchmark receipt binds exact
hashes of the installed executable, current evaluator, and emergency runtime
contract; binary or implementation drift invalidates the old pass rather than
inheriting its grade.

## Install a reviewed calibration

The evaluator writes a staging receipt with owner-only permissions. Installation
is a separate explicit step so a benchmark cannot silently arm the desktop app:

```sh
RECEIPT_SHA256="$(shasum -a 256 /path/to/emergency-calibration.reviewed.staging.json | awk '{print $1}')"
python3 bench/eevee-emergency/install_reviewed_calibration.py \
  --source /path/to/emergency-calibration.reviewed.staging.json \
  --expected-sha256 "$RECEIPT_SHA256" \
  --owner-confirmed-review
```

The installer requires the exact receipt hash and explicit owner-review flag,
rejects links and permissive files, installs atomically with mode `0600`, and
refuses to overwrite an existing calibration. It never contacts a network or
emergency transport. The desktop app loads the receipt on its next launch; a
calibration does not create a live calling route.

## Review and install the emergency stress profile

Emergency authorization has a second evaluation layer. Create consented local
trials for every condition in `stress-profile-schema.json`: normal, quiet,
raised, stressed, near/far, primary/secondary rooms, a separate-time session,
another person, and television playback. Each condition requires at least two
recordings. Other-person trials require documented consent and playback uses a
lawful fixture. No trial contacts an emergency endpoint.

First run with an unreviewed copy of `stress-acceptance.template.json`. The
evaluator writes metrics only. After Connor reviews the exact trial-set digest,
labels, and thresholds, mark the acceptance reviewed and rerun with fresh paths:

```sh
python3 bench/eevee-emergency/stress_profile.py \
  --results /path/to/stress-results.json \
  --acceptance /path/to/stress-acceptance.json \
  --voiceprint "$HOME/Library/Application Support/com.eevee.desktop/voiceprint.json" \
  --emergency-calibration "$HOME/Library/Application Support/com.eevee.desktop/emergency-calibration.reviewed.json" \
  --source-calibration "$HOME/Library/Application Support/com.eevee.desktop/voice-source-calibration.reviewed.json" \
  --output /path/to/emergency-stress-profile.reviewed.staging.json
```

The owner-acceptance floor is at least 98%. Non-owner and playback rejection
must both be 100% because a false emergency authorization is not tolerable.
The loadable receipt contains exact hashes of all three runtime dependencies.
Installation is an explicit separate action:

```sh
PROFILE_SHA256="$(shasum -a 256 /path/to/emergency-stress-profile.reviewed.staging.json | awk '{print $1}')"
python3 bench/eevee-emergency/install_reviewed_stress_profile.py \
  --source /path/to/emergency-stress-profile.reviewed.staging.json \
  --expected-sha256 "$PROFILE_SHA256" \
  --owner-confirmed-review
```

The installer refuses links, permissive files, changed dependencies, stale
destinations, or missing explicit review. Re-enrolling Connor or replacing
either calibration invalidates the profile until it is evaluated again.

## Verification

```sh
python3 -m unittest discover \
  -s bench/eevee-emergency/tests \
  -p 'test_*.py' -v

python3 bench/eevee-bench/run.py \
  --manifest bench/eevee-bench/manifest.json validate
```

EEVEE-BENCH treats `stable_real_environment_emergency.json` as required
evidence. Until real recordings are reviewed and the receipt passes, the suite
correctly remains missing rather than inheriting success from simulation.
