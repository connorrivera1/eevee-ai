# What the UI needs from the Rust side

Requests raised by work in `apps/desktop/ui/src/` that cannot be done there.
Nothing in this file has been applied — the UI is shipped working against
today's wire contract, and each item below is an improvement on top of it, not
a prerequisite. Written rather than edited directly because other sessions own
`apps/desktop/src/*.rs` and `crates/` right now.

## 1. The transcript can only reach the replay window

`MissionControlSnapshot.conversation_log` is bounded to
`REPLAYED_CONVERSATION_ENTRIES` (`crates/eevee-runtime/src/lib.rs`, the drain
in `record_conversation_exchange`). It is persisted and restored at boot by
`eevee-db`, so the HUD's transcript panel does show yesterday's turns — but
only the last N of them, and N is chosen for how much context the *model*
replays, which is a different question from how far back the *owner* can
scroll.

Everything older is in `conversation_archive`, which is not on the wire.

Ask, in preference order:

1. A command — say `conversation_archive_page { before_id, limit }` — returning
   `ConversationEntry`-shaped rows oldest-first, so the panel can page in
   history as he scrolls up. This is the one that actually answers "all the
   logs and transactions said between me and Eevee".
2. Failing that, a separate `conversation_history` field on the snapshot with a
   larger bound than the replay window, so the two limits stop being the same
   number by accident.

Until either lands, the panel scrolls the full replay window and no further.
It does not pretend otherwise: there is no "load more" affordance to click that
would do nothing.

## 2. News refresh cadence, and where the ordering now happens

`NEWS_REFRESH_INTERVAL_MS` is `300_000` in `apps/desktop/src/ambient_hud.rs`.
That is inside the cadence the owner asked for (2–5 minutes) and is left alone.
If it ever needs to move, 120_000 is the low end worth considering — but note
that the "feeds are not up to date" complaint was **not** the interval. It was
ordering: the provider concatenates its rungs, so `news.items` arrives in the
order the fetches finished, and every UI consumer took `slice(0, 3)` off the
front. A story filed two minutes ago behind a rung that answered first was
never displayed.

That is now fixed UI-side in `freshestNewsItems` (`jarvisHudModel.ts`), which
sorts by `published_at_unix_ms` and dedupes near-identical headlines before
anything is capped.

Two things would make it better at the source:

- **Sort `news.items` newest-first before serialising.** The UI would keep its
  own sort regardless — it cannot trust ordering it did not do — but it would
  stop mattering which rung was fastest.
- **Deduplicate across rungs by `story_id`.** The UI dedupes on a normalised
  title because that is all it can do from the outside; the provider knows the
  canonical link and can do it exactly. Google News in particular returns the
  same story with a ` - Reuters` suffix that another rung carried bare.

## 3. `published_at_unix_ms == 0` is ambiguous

Some feed items arrive with no publication time and the field serialises as
zero. The UI ranks those last, on the grounds that unknown recency should not
outrank reported recency — but zero is indistinguishable from a genuine epoch
timestamp, and it is also what a parse failure would produce. An
`Option<u64>` / `null` on the wire would let the UI say "time unknown" in the
row's byline instead of silently omitting the clock.
