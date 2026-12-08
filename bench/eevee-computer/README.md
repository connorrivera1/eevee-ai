# EEVEE-COMPUTER-BENCH

This benchmark deliberately separates deterministic controller coverage from
real-browser proof.

- `manifest.json` exercises the Rust computer-session state machine and the
  production `script/eevee-browse` contract without opening a browser.
- `real_environment.py run` drives that same production controller against a
  real headless Chrome process and a loopback-only fixture.

The existing deterministic suite cannot establish that a browser was actually
started, input was actually posted, a crash was really recovered, or Connor's
personal workspace remained untouched. The real-environment receipt exists for
those claims.

## Safety boundary

The real runner:

- creates a new temporary Chrome profile;
- uses a random CDP port and a random loopback fixture port;
- runs Chrome headlessly, so it does not take Connor's screen or pointer;
- blocks non-loopback DNS in the Chrome wrapper;
- never attaches to personal Chrome;
- never contacts ports 3000 or 3130;
- uses dummy credentials only and refuses to write them into its receipt;
- refuses to click a purchase control;
- records the exact benchmark-owned browser PID before stopping it; and
- refuses to start while model-heavy work is active or swap exceeds its gate.

Run it only in a low-load window:

```sh
python3 bench/eevee-computer/real_environment.py run \
  --repo-root . \
  --output artifacts/eevee-bench/evidence/stable_real_environment_computer.json
```

Receipt paths are immutable. `ensure` reuses evidence only when it is bound to
the exact current controller, isolation wrapper, harness, and Chrome version;
otherwise it creates a new versioned receipt without overwriting history:

```sh
python3 bench/eevee-computer/real_environment.py ensure \
  --repo-root . \
  --directory artifacts/eevee-bench/evidence
```

The model-loaded EEVEE-BENCH process should consume and verify this receipt; it
should not start Chrome inside the candidate model's resource group. Verify an
existing receipt without opening a browser:

```sh
python3 bench/eevee-computer/real_environment.py verify \
  --input-directory artifacts/eevee-bench/evidence \
  --repo-root . \
  --case-output artifacts/eevee-bench/evidence/stable_real_environment_computer.verified.json
```

The receipt requires all fixed cases: isolated launch, no personal-profile
attachment, prompt-injection demotion, domain confinement, multi-page
navigation, validation-error honesty, crash recovery without replay, text and
save verification, scroll verification, related-tab isolation, wrong-tab
refusal, tab continuity, confidential dummy credential fill, purchase refusal,
verified release, and loopback-only provenance.
