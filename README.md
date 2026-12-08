# Eevee (formerly known as Friday)

Eevee is my attempt at building a Jarvis style personal AI assistant that runs
locally, on my own machine, under my own control. Not a chatbot in a browser
tab. A persistent system with a voice, a face on a HUD, memory, tools, and
several agent personalities: Sol, Terra, and Luna.

It never became the finished assistant I imagined. This repository is the real
state of the work, published so the work itself can be seen.

## How I built it

I used AI to help with AI. That is what I do.

I designed the system. I wrote the directives, set the requirements, decided
what counted as done, and directed AI coding agents to build it. I did not
hand write the Rust. The design and direction documents are in this repo,
including the master work directive in `docs/architecture/` and the gap
analysis that tracks, honestly, what was finished and what was not.

My job in this project was the idea, the architecture, and the orchestration:
getting AI systems to build and check each other's work, and holding the
result to acceptance tests instead of vibes. The build script in `script/`
runs the test suites, and compilation alone was never treated as completion.

## What is in here

- A Rust workspace of 17 crates (`crates/`): the runtime, kernel, agents,
  intelligence layer, capabilities and skills registries, memory and database,
  MCP tooling, and the voice pipeline.
- A Tauri desktop app (`apps/desktop`) with a React and TypeScript HUD: an
  orb, map, news, and briefing surfaces.
- A local voice pipeline (`crates/eevee-voice`): a custom "Hey Eevee" wake
  word, Silero voice activity detection, local transcription, and turn and
  interruption handling, so it could listen without being talked over.
- A local conversational model: I fine tuned a small model (a LiquidAI
  LFM2.5 1.2B adapter) to act as the always on Presence and served it on the
  machine itself. The training and evaluation code is in `modeling/presence/`.
- Agent personalities (Sol, Terra, Luna) wired into the runtime's routing and
  goal coordination.
- `apps/rankforge`: a separate, deterministic media pipeline I built in the
  same repo for a different project.
- `bench/`: end to end and failure injection acceptance tests.

## What worked

More than I sometimes give it credit for. The system ran persistently on a
Mac mini as a local assistant core. The voice pieces worked: wake word, voice
activity detection, and transcription on the machine, with no cloud round
trip. The fine tuned local model passed the acceptance gates I set for it and
handled conversation on device. The HUD rendered real briefing, map, and news
surfaces.

## What did not work

It never converged into the one reliable, always there assistant I wanted. I
kept widening the scope: HUD parity, map fidelity, briefing quality, agents,
presence training, a second app in the same repo. Each piece got built. The
whole never got finished to the standard I had in my head, and I eventually
stopped.

What I learned is the actual point of this repo. Directing AI agents can
produce a very large amount of real software very fast. That was never the
hard part. The hard part is scope, and verification, and finishing. If I did
it again I would build one-tenth as much and hold it to twice the standard.

## About this snapshot

This is a public snapshot of the source from the original private repo.
Model binaries, generated media, my operational journals, and the training
data files are not included. The code and the design documents are the work,
and they are here as they were written.
