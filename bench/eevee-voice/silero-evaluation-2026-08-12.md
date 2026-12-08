# Local VAD evaluation

Date: 2026-08-12  
Machine: Connor's Apple M5 Pro MacBook Pro, 24 GB unified memory

## Decision

Use Silero VAD v6 as the first benchmark candidate, behind the replaceable
`SpeechActivityDetector` interface. Do not promote it until Connor's real-room
recordings calibrate its probability and end-silence thresholds.

Reasons:

- the official model is streaming, local, MIT-licensed, roughly 2 MB, and
  supports 8 kHz and 16 kHz audio;
- the official release reports v6 improving noisy real-life error by 16% and
  multi-domain validation error by 11% over v5;
- the upstream documentation reports sub-millisecond processing per 30+ ms CPU
  chunk and publishes multi-dataset quality metrics;
- the v6.2 release specifically improves unusual, muted, and low-quality speech,
  which matters for distance and distressed-speech cases;
- ONNX keeps the model isolated behind the existing Rust trait instead of
  coupling microphone policy to a Python process.

Primary sources:

- <https://github.com/snakers4/silero-vad>
- <https://github.com/snakers4/silero-vad/releases>
- <https://github.com/snakers4/silero-vad/wiki/Quality-Metrics>
- <https://github.com/snakers4/silero-vad/wiki/Version-history-and-Available-Models>

## Local runtime result

The optional Rust adapter loaded the bundled ONNX model successfully on arm64.
Its tests verified silence rejection, explicit 8/16 kHz input enforcement, and
the benchmark-receipt requirement.

Release-mode probe after 20 warm-up chunks:

```text
model=0.6.0 frames=1000 total_ms=144.722 average_us=144.721
```

Each chunk represents 32 ms at 16 kHz, so inference consumed about 0.45% of
realtime duration on this machine. This establishes latency feasibility only;
silence and synthetic mechanics are not acoustic-accuracy evidence.

## Alternatives and limits

The existing WebRTC VAD is retained only as a baseline comparator. It is cheap
and mature, but its binary voiced/unvoiced decision does not remove the need for
speaker, source, addressee, or turn state. It must not recreate the earlier
“any sound starts a conversation” behavior.

Silero's own v6 notes identify persistent confusion around music with
voice-like instruments and some very high-pitched voices. Source classification
and the downstream fail-silent addressee gate therefore remain mandatory even
if Silero wins the local VAD comparison.

Noise suppression is a separate replaceable stage. The current web capture
requests local echo cancellation, noise suppression, and automatic gain
control. A native capture migration should evaluate AVAudioEngine voice
processing, which Apple documents as providing echo cancellation, noise
suppression, and automatic gain control:
<https://developer.apple.com/videos/play/wwdc2023/10235/?time=793>.

## Promotion gate

Silero remains optional until EEVEE-VOICE-BENCH includes labeled Connor speech
at multiple distances and stress levels plus television, music, HVAC, typing,
impacts, overlap, and quiet pauses. The winning VAD configuration must be bound
to that recording-set digest; no example threshold is accepted as production
configuration.
