# EEVEE Resource Soak

This captures actual macOS resource evidence at a fixed cadence and verifies duration, sample continuity, EEVEE memory growth, swap growth, browser-process growth, required local listeners, and local-model health/latency.

The acceptance receipt is deliberately bound to the directive's permanent host: an Apple Silicon Mac mini with exactly 16 GiB of unified memory. A development run on the 24 GiB MacBook Pro is useful evidence, but it cannot pass the permanent-host gate. The required resident listeners are local STT `8177`, Presence `8178`, local TTS `8179`, and the isolated browser `9333`.

Capture each required window separately. A partial or interrupted capture is retained but cannot pass:

```sh
python3 bench/eevee-resource/soak.py run \
  --duration-hours 4 \
  --interval-seconds 30 \
  --output artifacts/eevee-bench/evidence/resource-soak-4h.json

python3 bench/eevee-resource/soak.py run \
  --duration-hours 24 \
  --interval-seconds 30 \
  --output artifacts/eevee-bench/evidence/resource-soak-24h.json

python3 bench/eevee-resource/soak.py run \
  --duration-hours 72 \
  --interval-seconds 30 \
  --output artifacts/eevee-bench/evidence/stable_real_environment_resource_soak.json
```

Verify the final window only after EEVEE and the required local services were intentionally running for the full capture:

```sh
python3 bench/eevee-resource/soak.py verify \
  --input artifacts/eevee-bench/evidence/stable_real_environment_resource_soak.json \
  --minimum-duration-hours 72 \
  --require-model \
  --case-output artifacts/eevee-bench/evidence/stable_real_environment_resource_soak.verified.json
```

The verifier never treats a missing listener, unavailable model, interrupted run, or short window as a pass.
