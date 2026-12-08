# Eevee Conversation & Intelligence — durable decision log

**This file is to `prompt.rs` / `conversation.rs` / the briefing pipeline what
[`HUD-STATE.md`](./HUD-STATE.md) is to the HUD.** It exists because those files
are exactly the kind where "why is `humor_policy` worded like that" becomes a
mystery in three months without a paper trail, and until now there was nowhere
to write the answer down: `STATE.md` is the reel-feature build log and is
closed, `FEATURE-BUILD-STATE.md` is a catalogue, and
`docs/architecture/conversation-boundary.md` is a specification rather than a
record of decisions.

Entries are `C-D<n>`, newest first. The Constitution
(`docs/architecture/monday-architecture-constitution.md`) still wins every
conflict.

---

**C-D9 — the register moved into the prompt, and the owner's own name was
being thrown away (owner voice spec, 2026-07-27 ~21:00).** The owner asked for
Eevee to talk "the way Eevee would talk to Tony Stark", wrote out ~60 sample
lines, and answered four calibration questions: interject *when she has
something real*; push back by *stating the objection flat, once*; keep it
*tight, with rare exceptions*; use his name *occasionally, for warmth*.

**A corpus is the wrong primary mechanism and was never treated as one.** A
fine-tune shifts a register; it cannot cover utterances nobody wrote a sample
for, and the owner said so himself: *"I know you can't code literally every
possible word combination… just keep the same general tone and consistency."*
So the rules went into `prompt.rs` as a `# Register` section, which governs
every turn today with no training run: bad news delivered in the same flat
register as good news (with the softener openers named and banned), the filler
and butler-register bans as explicit word lists, never restate the order back,
say what breaks *once* then comply, cut in when she holds something that changes
where he is heading, and wit only when it is about something true in that
specific moment. The 1,786-pair corpus in `research/eevee-voice` remains the
*consistency* layer for a later LoRA, not the source of the behaviour.

**The name was a live bug, not a preference gap.** `OwnerProfile::default` had
`allow_personal_name: false`, and `validate_eevee_response` (`prompt.rs`)
rejects the **entire reply** when a disallowed personal name appears in it. So
every warm "Connor." and — worse — every critical interrupt that leads with his
name, which is the one place the name carries real weight, was generated and
then discarded. Flipped to `true`, and the policy text rewritten from a
permission gate ("only when verified owner memory records that permission") to a
*frequency* ("occasionally… far less often than the forms above, and never as
routine punctuation"), because saying it rarely is the entire reason it lands.

**The late-night register lives in the TURN prompt, and that placement is
load-bearing.** `EEVEE_HERMES_SYSTEM_PROMPT` is installed once per gateway
*process*, so anything time-varying placed there freezes at whichever hour the
app happened to start. `lateNightBlock` is evaluated per utterance against the
real clock. It only ever applies when the owner speaks first — quiet hours
(`C-D8`) already stop Eevee initiating — so it changes warmth, not volume, and
it hands the wit back completely the moment something is actually wrong.

**Barge-in was destroying the only memory Eevee had.** Continuity is
provider-side: Hermes accumulates turns within a session, which is why the turn
prompt deliberately carries facts rather than replaying `conversation_history`
(and why `boundedRuntimeContext` deletes that field — correctly). The hole was
at session *boundaries*: interrupting Eevee rotates the session
(`performHermesSessionRotation`), the old session's history dies with it, and
nothing seeded the new one. The Hermes log shows this plainly — `history=0`,
`history=2`, `history=4`, then a fresh session back at `history=0`. Now a
bounded transcript is seeded into the first prompt of each new session and never
again, oldest-dropped-first under a 4,000-character budget so what survives is
the exchange he is in the middle of, not the distant past.

Measured for context, since "make it almost instant" shaped these choices: plain
conversational replies run a **3.4s median / 6.5s p90** against Hermes' own logs
(93 turns), with non-API overhead at 0.2s — the loop is not the problem,
generation is. Mean reply length was 255 characters, above the one-to-three-
sentence rule, so the terseness rules above are a latency fix as much as a
voice one.

**C-D8 — night silence is two mechanisms, not one, and the break-glass demands
confirmation (2026-07-27).** The owner's rule: silent 12:00am–8:00am, "and I
will not be briefed on everything until she sees I have opened the app again…
8 am is just the hard silent timer." Read carelessly that is one rule with a
start and an end. It is two, and `apps/desktop/ui/src/quietHours.ts` keeps them
separate because collapsing them produces the exact failure he described:

- The **window** is a clock fact, 00:00–08:00 local.
- The **hold** is a consent fact. Eight in the morning stops the *timer*. It
  does not start the talking. She stays quiet until he deliberately opens the
  app, whether that is 08:01 or the following Tuesday.

So quiet is `window OR not-yet-acknowledged`, and `quietPeriodStart` anchors
acknowledgement to the night it belongs to — which is what makes Monday's
10am open stop satisfying the hold when Tuesday comes round, with no per-night
bookkeeping stored anywhere.

**What is deliberately NOT gated: replies to the owner.** "Wait for my
direction when I wake up" is an instruction about unprompted speech, not a vow
of silence. Ask her something at 2am and she answers. Only proactive output
consults the gate, which is why the gate sits at the *decision* sites rather
than at `ElevenLabsPcmSpeechPlayer` — the audio layer is a genuine single
chokepoint and gating there would have been airtight and wrong, because at that
layer an answer and a headline are both just text.

**Presence could not be reused.** `lastPresentRef` (`App.tsx:303`) re-stamps
every 900ms whenever any view other than the sleep face is up, so a machine
left running in an empty room reads as continuously present. Opening therefore
means explicit intent only: the activation shortcut, a sleep-face click, a Dock
reopen.

**The break-glass, and why it needs a dwell.** A blanket mute also silences a
carbon monoxide alarm, so a life-safety carve-out exists — raised with the
owner rather than decided quietly, and approved with one condition: "I don't
want it waking me up in the middle of the night for a false alarm." That
condition is load-bearing, because nuisance trips are the *normal* behaviour of
these devices. Being on the allow-list is therefore not sufficient:
`isConfirmedLifeSafety` requires a per-source dwell (smoke 30s — the most
nuisance-prone, since steam and toast both clear well inside it; CO and gas 20s;
water 60s; medical alert 0s, because a person pressed a button and delaying that
would be indefensible) **or** corroboration from a second sensor. Intrusion has
an infinite dwell and so can only ever confirm by corroboration — a single trip
is a cat. Unconfirmed alarms are not discarded; they queue and he reads about
them in the morning. A false alarm he never heard is exactly what makes the real
one credible.

The list is data, kept short, so "what can wake me at 3am" has a readable answer
instead of being an emergent property of a hundred call sites. It means physical
harm while asleep — not "urgent". A production outage waits until morning.

**C-D7 — the three conversational actions: validated core built, gateway
wiring deliberately not (2026-07-27).** `show_map`, `show_chart` and
`open_article` now exist as a single validated dispatch path in
`crates/monday-runtime/src/presentation_actions.rs`, registered as one tool
descriptor (`eevee.presentation.show_surface`, ReadOnly,
`ApprovalRequirement::Never`) and one policy rule. Twelve tests, and the ones
that matter are the refusals.

**Reference arguments, not values — the reason spelled out.** Briefing content
reaches the model tagged `trust: "untrusted_external"` and flows into the same
context that emits these actions. A model-supplied URL for `open_article`
would therefore be a live path from a headline to an attacker-chosen
destination, with nothing between them but an instruction asking the model not
to be fooled. So: `open_article` takes a rundown story id and the runtime
resolves the URL *it* fetched; the schema has no `url` property at all and
`parse` rejects the field outright if one is sent anyway. `show_chart` takes an
instrument that must resolve against what the ambient provider is actually
polling, so a plausible ticker Eevee does not track is a rejection rather than
an empty panel presented as data. `show_map` is the one value argument,
because places come out of prose and there is no id to name — bounded by an
allow-list of characters and a length cap, and failing closed when it does not
geocode. Tests cover each refusal, including that a real place name survives
sanitising unharmed ("Coeur d'Alene", "Nouvelle-Aquitaine, France").

This was blocked when C-D5 was written; the `<link>` and `story_id` work done
for the article widgets is precisely what unblocked it.

**No approval prompt, and that is the decision not an oversight** (§7.6):
read-only reversible view changes. A dialog in front of a map appearing would
destroy the fluency the feature exists for and train the owner to dismiss
approval prompts reflexively, degrading that mechanism everywhere it matters.
The runtime still validates; authorization is standing.

**What is deliberately not done: the Hermes bridge wiring.** For the model to
*call* these, a tool has to be registered in the Python bridge inside
`hermes_gateway.rs`, its request canonicalized in Rust the way
`sanitize_navigation_approval` handles `eevee_navigate`, and the UI has to
execute it and return a receipt — the approval round trip is the IPC, since
the work happens in the webview rather than in Python. That path is well
understood and `eevee_navigate` is the exact template.

It is not written yet because it cannot be exercised without a live Hermes
gateway and an API key, and a half-wired tool in the bridge sits directly in
the voice path. Shipping code into that path that has never once been run
would be exactly the "never claim a fix works without evidence" failure
`COMMUNICATION.md` exists to prevent. The validated core it will call is done
and tested; the plumbing is a known, scoped remaining step.

**C-D6 — three sources at a time, from three different newsrooms, and the
next three on request (owner review of C-D5, 2026-07-27: "you pulled up the
same video twice … it should mix different videos and articles"; "three
sources at a time, then ask me if i want more, then switch out the old clips
for new ones"; "those videos should show up anywhere BESIDES the sleep
screen").**

The duplicate the owner saw was a capture fixture using one URL twice, but
looking for it found three real defects behind it.

**Same clip, two panels.** The widget id was `clip-<story>-<video>`, so two
stories about the same event — which is exactly what a rundown of one
developing story looks like — produced two panels of identical footage. The id
is now the clip alone, and the expansion dedupes by video id across every
subject it fans out over.

**Same newsroom, every panel.** Ranking purely by relevance reliably returns
one broadcaster's report, its own re-upload and its shorts cut in the top few
results. Four panels of the same footage is not coverage; the point of putting
several clips up is several *angles*. `rank_story_candidates` now takes the
best candidate from each distinct channel before any channel gets a second,
falling back to filling spare slots from channels already seen — diversity is
a preference, not a quota, because an empty panel is worse than a second
angle. This needed `%(channel)s` in the `yt-dlp` listing, which was not being
asked for, and a real `StoryCandidate` type in place of an `(id, title)`
tuple. An unnamed channel never blocks a diversity slot: it cannot be proven
distinct, so it queues rather than competes.

`choose_story_candidate` is now literally `rank_story_candidates(.., 1)`, so
the single-clip pane and the multi-clip wall cannot drift apart on what the
best match is.

**All clips, then all articles.** Slots are handed out in list order, so an
ungrouped list put every clip in the first row and every article in the last —
two walls rather than one mixed one. `interleaveByKind` round-robins across
kinds while preserving each kind's own ranking, leading with the map because
the place anchors what the other panels are about.

**Paging, not piling.** Three clips per request, and "show me more" advances a
page cursor and *replaces* the clips rather than appending — a wall that only
grows would hit the eight-panel cap and start silently evicting the panels the
owner was looking at. Ranking runs over the whole candidate list each time and
the page is sliced from it, so page two is the clips ranked 4th–6th rather
than a fresh ranking that might reshuffle what page one already showed. The
search itself widened from 6 candidates to 24, because paging needs something
to page into and six results is frequently three outlets and their re-uploads.
Eevee is told to offer another round rather than the prompt being templated,
and when the coverage genuinely runs out she is told to say so plainly rather
than re-showing the same clips.

**Not on the sleep screen.** A wall of live video over a resting face defeats
the point of it resting. The layer renders nothing on `sentinel` — the panels
are *hidden, not closed*, so they are still there on waking.

**Honest scope of "source the web", since the owner asked:** clips are a
YouTube search, so effectively unlimited within YouTube but not arbitrary web
search; articles come from the RSS feeds Eevee already polls (BBC World, NPR,
Fox, plus Google News on a named topic) and are matched by headline overlap
rather than re-fetched. Widening beyond those two is a real change, not a
tuning knob.

**C-D5 — the widget wall: several places, several clips, several articles, at
once, from anywhere (owner feature request, 2026-07-27: "ask for a news
briefing and specifically ask where this happened … open the map, go to the
location … then pull up a mini widget of the same video player"; then "it can
pull up multiple locations and multiple videos and live streams at once too …
more than one video or article of things pertaining to the topic I'm asking,
not just one … these widgets should be accessible from anywhere in the UI").**

Four pieces, each of which had a prerequisite that had to be built first.

**Where did this happen — `storyLocation.ts`.** Deliberately *not* a curated
gazetteer: a hand-maintained place list is wrong the day a story breaks
somewhere nobody thought to add, and news happens everywhere. The module only
*proposes* — it pulls proper-noun phrases out of a headline and summary and
ranks them — and the caller resolves them against the real geocoder, which is
a gazetteer of the whole planet that nobody here maintains. Ranking signals,
in strength order: a locative preposition in front ("near Bordeaux") is worth
six times the base score and is what makes a place beat the person who opened
the sentence; then being in the title; then being past the first half; then
being multi-word.

Three rules earn their place by being non-obvious:
- **Sentence-initial single words need corroboration.** These feeds write
  sentence-case headlines, so mid-sentence capitalisation is real evidence and
  the first word is none. "Inflation slows for a third month" and "Rescue
  teams reach the last village" open with ordinary words no list could
  enumerate, and a geocoder will find *something* — there is a Rescue in
  California. Accepted cost, recorded because it is real: a headline whose
  only mention of its location is its very first word yields nothing and
  Eevee says she cannot place it. That is the right side to err on; a map
  centred on California and narrated as a French wildfire is unfalsifiable
  from the owner's side.
- **Phrase-level and word-level exclusions are separate lists.** "New" belongs
  in the first and emphatically not the second: alone it is headline noise, but
  inside a phrase it opens New York, New Delhi, New Orleans, New Zealand and
  New South Wales.
- **`isConfidentMatch` gates the geocoder's answer.** Open-Meteo answers almost
  anything with something, so a returned name must correspond to what was
  asked, on a whole-word boundary. Without it a surname becomes a village and
  Eevee states it as fact.

**More than one of everything.** `find_story_videos` ranks and resolves up to
four clips concurrently, sharing `rank_story_candidates` with the
single-answer path so "one clip" and "several clips" can never disagree about
what is on topic. Articles come out of the ambient feed Eevee already holds
rather than a fresh fetch — that feed is the most current thing in the
process, so "more coverage of this" should agree with what is already on
screen. Plural phrasing ("where is *all* this happening") widens from the
story being narrated to the whole rundown, which is how one question puts
several places up at once.

**Prerequisite that was blocking §7 and is now unblocked.** The RSS parser
never read `<link>` at all, so a story's only identity was its own headline —
untrusted external prose that gets edited between fetches — and nothing could
open the article it came from. `NewsItem` now carries `article_url` (http(s)
only; anything else is dropped rather than sanitised) and a `story_id` hashed
from source plus link. That is exactly the missing half of `open_article`,
whose whole design depends on the model naming an id and the runtime resolving
a URL it fetched itself.

**The wall itself.** `hudWidgets.ts` is pure and slot-based: panels that
overlap each other or the chrome read as a bug rather than a HUD, and a
deterministic layout is one that can be asserted on without rendering — there
is a test that brute-forces every slot pair for overlap, and one that keeps
every slot clear of the bottom band where the dock, the ring and the status
tags live on *every* surface. `HudWidgetLayer` mounts once in `App.tsx`
outside the `ambientView` switch, which is what "accessible from anywhere"
means structurally; the layer is `pointer-events: none` with panels `auto`, so
the surface underneath stays fully usable with a wall on screen.

Caps are two, not one: eight panels overall, but only three maps, because
every map widget is its own WebGL context and browsers grant a small finite
number before silently dropping the oldest — a failure that looks like a
rendering bug rather than a limit. Trimming maps independently also stops a
burst of them evicting every clip.

**One player, not two.** `HudVideo` is now the single `<video>` in the
product; `BroadcastPane` and every widget render it. That was the owner's
phrasing ("the same video player that's already embedded within the media
section") and it is the H-D21 ring lesson applied elsewhere: a component
copied per surface is a component that looks different per surface within a
month.

Two bugs found and fixed by looking at captures rather than by reasoning:
`MiniMap` came up blank on some surfaces because MapLibre measures its
container once at construction and a widget is still animating in — a
zero-sized canvas renders nothing, with no error, which reads as a broken map
rather than a mistimed one; a `ResizeObserver` fixes it and also covers window
resizes under a pinned panel. And the top slot row started high enough to
cover the map surface's place card.

References `hud-widgets-{map,sentinel,news}.png` in this folder, captured
through the real shell at 1440×900 with a live HLS stream in the players.

**C-D4 — news/media commands are a claim ladder, and the claim was silencing
her (owner question, 2026-07-27: "what about the news/media and its
conversational patterns?").** Every spoken or typed utterance runs a regex
ladder in `App.tsx` — map exit, map, named channel, live news, named topic,
general news, travel, schedule — and the first match **claims** the utterance:
`onOwnerCommand` returns true, and `handleScribeCommitted` then returns
without starting a conversational turn at all. Two consequences, both bad, and
the first one quietly defeated C-D2.

**A follow-up was being answered by rebuilding the rundown.** `WORLD_QUESTION`
is deliberately broad (`what's|anything … happening|going on|new`), on the
sound reasoning that failing to raise the news when asked is worse than a
spurious read-only panel. But mid-briefing, "what's going on with that?"
matched it, so Eevee tore down the surface and rebuilt *the same rundown*
instead of answering — the owner's "the conversation has to start over", one
regex. Worse, because the utterance was claimed it never reached the model, so
the `active_topic` signal from C-D2 was never even consulted on precisely the
turns it was built for. `detectNewsTopic` had a sharper version of the same
bug: "what's going on with that" extracted the topic `"that"` and ran a live
news search for the literal word. `detectMapIntent` had already refused bare
pronouns for exactly this reason; the news path had not.

Fixed with `isFollowUpUtterance`, and the asymmetry is deliberate: an explicit
raise verb ("show me", "pull up", "put on") always wins, so only a bare
anaphoric question falls through to the conversational path. A false negative
costs today's behaviour; a false positive would stop the news appearing when
plainly asked for. Guarded on both entry points — the spoken ladder and the
typed submit handler — because two entry points that disagree is its own bug.
Pronoun subjects are now rejected inside `detectNewsTopic` itself.

**Raising a surface was the whole reply.** The claim path is commented "the
surface it raises is the answer, so no Hermes turn starts", which is right for
the rundown — that narrates itself — and wrong for everything else: "put on
Sky News" tuned the pane in total silence, and so did the map. That is the
walkie-talkie feel again, in a different place. `remarkOnSurface` now composes
one short spoken line for the surfaces that have no narration of their own,
fired only once the thing actually resolved — a geocode miss or an unreachable
stream stays quiet rather than narrating an arrival that did not happen. The
line is generated, never templated: a fixed "Here you go" is exactly the
canned acknowledgement `eevee_core_instructions` bans, so if composition
fails she says nothing rather than falling back to one.

Left alone on purpose: the rundown path stays claimed and silent, because
`presentStories` already narrates it and adding a second speaking path would
talk over it.

**C-D3 — the rundown's filler was never the model's (owner `/goal`,
2026-07-27: narration "reads as generic").** The prompt was a suspect and a
real one, but it was not the whole cause and on its own a prompt rewrite would
have changed nothing the owner could hear.

`buildNewsNarrationSegments` (`jarvisHudModel.ts`) wrapped every story in
hardcoded scaffolding that was synthesized and spoken as its own audio
segment regardless of what the engine produced: a stock lead ("Here are the
top 3 stories right now. I'll take them one at a time."), a fixed opener per
story (`"Starting with"`, `"Next,"`, `"And third,"`) and a fixed handoff
(`"Moving on."`, `"Next story."`, `"That's the rundown."`). So each story was
narrated as *canned line → model line → canned line*, and the owner heard the
canned two thirds. All of it is gone. When the engine composes a line, that
line is the whole segment; a transition, if a story needs one, is the model's
job and lives inside the sentence. This is also just the existing
`eevee_core_instructions` ban on "stock phrases" and "scripted conversational
reactions" finally applying to the rundown, which had been holding itself to a
laxer standard than the rest of Eevee.

`buildRundownPrompt` was rewritten alongside it, from "explain what is
actually happening and why it matters" — which a model can satisfy with an
airy restatement — to a checkable contract: every sentence carries a named
person, place, organisation, number, date, figure or stated cause from the
supplied material; no filler transitions, enumerated by name; no restating the
headline; no fact that was not supplied. The machine-readable half of the
contract is unchanged and load-bearing — `parseRundownReply` returns null and
silently reverts to raw newsroom blurbs the moment the reply is short of one
line per story, so "exactly N lines, same order, no numbering" must survive
any future edit.

One input problem the prompt cannot fix on its own, recorded so it is not
rediscovered: `find_topic_news` blanks a story's summary when the feed's
description is the headline echoed back, which for Google News is nearly
always. On that path the model is handed a headline and nothing else. The
prompt now says so explicitly and tells it to keep those lines short rather
than pad them, because the alternative to a thin line on a thin source is not
a rich line — it is a fabricated one.

**C-D2 — `active_topic`: continuity is a fact the runtime reports, not
something the model re-infers (owner `/goal`, 2026-07-27: replies feel
"open-ended", the conversation "has to be restarted from scratch").**

The spec attributed this to `ConversationContext` carrying untagged turn
history. Reading the code found something sharper: **the model never sees the
history at all.** `boundedRuntimeContext` in `hermesVoice.ts` deletes
`conversation_history` from every turn prompt, with tests asserting it stays
deleted. That is a deliberate and correct boundary — the turn prompt carries
facts, not a transcript replay, and dumping forty turns into every prompt
would be both bloat and a privacy regression — but it means the 40-turn window
Rust carefully assembles is thrown away, and continuity rests entirely on the
Hermes gateway's own session memory, which is destroyed whenever one turn
interrupts another. "The owner is still on the Iran story" was not a weak
signal; it was no signal.

So the fix is not to un-delete the history. It is to carry the one fact that
matters, compactly:

- `TopicRef { label, source, reference, last_referenced_unix_ms,
  turns_since_reference }` on `ConversationContext`, with a closed source
  vocabulary (`briefing` | `map`).
- Populated by the Presentation Engine reporting what it is actually showing
  — the briefing story being narrated this instant, the place the map flew to
  — through a new `set_active_topic` command. This respects the engine
  boundary: Presentation reports an observed fact, the runtime owns the state,
  the model only reads it. It is not a second inference path and it costs no
  extra model call.
- Aged one turn per completed exchange in `record_conversation_exchange`,
  dropped after `TOPIC_STALE_AFTER_TURNS = 6`. Ageing by *turns* rather than
  seconds is the point: a topic survives a long pause perfectly well and does
  not survive the owner talking about three other things. Ageing happens there
  rather than in `conversation_request`, which is a pure read that may run more
  than once for one utterance and would double-count.
- Surfaced as an explicit labelled block above the request, not as another key
  in the context JSON, because resolving "that" wrongly is the failure being
  fixed and it deserves the strongest position in the prompt.

**Do not move this into `eevee_core_instructions`.** That string is baked
into the Hermes gateway *process* as an environment variable at spawn and the
gateway restarts only when it changes — a per-turn topic label there would be
either permanently stale or would kill and respawn a Python process on every
single turn.

**C-D1 — humour is about aim, not frequency; and a reply ends on a specific
(same `/goal`).** The old `humor_policy` invited dry wit "freely", which is
how an assistant ends up being funny on a schedule rather than about the thing
in front of it — and with replies capped at one to three spoken sentences, a
joke costs a real fraction of the answer. Rewritten to name the target
instead: something true about what is actually happening, this time; one dry
clause inside a sentence already doing work; say nothing amusing rather than
reach for something generic.

The "replies feel closed" half is handled in `communication_style` and
`boundaries` rather than by asking for a friendly sign-off — the prompt
already correctly bans canned phrases, and "let me know if you need anything
else" is the canned phrase. Instead: end on the detail or implication that is
actually interesting, and treat the topic in play as still in play. A matching
boundary bans any closing line that would fit equally well at the end of any
answer, which is the precise, checkable version of "stop sounding finished".

This is prompt copy applied live, never example lines — reproducing an
illustrative dialogue verbatim would trip the existing canned-phrase ban the
moment it happened. It needs the owner's ear, not a test: read (better, hear)
a few real multi-turn exchanges and judge whether it lands between engaging
and trying too hard.

## Still open in this area

- **The three conversational actions (`show_map`, `show_chart`,
  `open_article`) are not built.** `active_topic` above is the half of §7 that
  makes a follow-up *land*; this is the half that lets a reply *do* something.
  Two findings shape whatever builds it:
  - The dispatch skeleton the spec says does not exist **does** exist:
    `eevee_navigate` is already a Hermes tool the model calls mid-turn, whose
    payload is canonicalized in Rust, bound to a kernel `CapabilityRequest`,
    auto-approved without an owner prompt when it matches the owner's own
    utterance, then executed. Model the three actions on it — and on the
    `eevee.briefing.present` tool descriptor, which is already the
    read-only, `ApprovalRequirement::Never`, schema-validated exemplar. Do not
    invent a parallel path; reuse `monday-actions`' existing
    `BriefingResourceKind` / `BriefingActionEffect` rather than a new enum,
    and remember `PolicyEngine` is deny-by-default, so an unregistered action
    name is `NeedsApproval` by construction.
  - **`open_article` cannot be built as specified yet.** The design depends on
    "the Rust runtime resolves that story ID to the URL it already holds from
    its own fetch". It holds neither: `NewsItem` has no id and no link, and
    the RSS parser never reads `<link>` at all. Capturing the link and giving
    stories a stable id is a prerequisite, not a detail — and until it exists
    the only way to build `open_article` would be to let the model supply a
    URL, which is precisely the prompt-injection path the spec is right to
    close. Ship `show_map` and `show_chart` first; they need no new data.
- **Durable memory** remains as `EEVEE_MASTER_PROMPT.md` §12.2 leaves it: the
  conversational path still has a 40-turn, 1,200-character recency window and
  no retrieval. `active_topic` is the first step past it and is deliberately
  scoped to within-session topic continuity.
