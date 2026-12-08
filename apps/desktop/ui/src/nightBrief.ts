/**
 * What Eevee says about the night, once the owner opens the app.
 *
 * # Why this is its own module
 *
 * It used to be a private function inside `App.tsx`, which is why it had no
 * tests, which is why it reached the owner reading twenty items aloud one at a
 * time with "From {source}, unverified:" in front of each. Pure logic that
 * decides what Eevee says out loud is exactly the thing that should be
 * testable without mounting a component.
 *
 * # The rule it has to satisfy
 *
 * Two things are in tension and both are real.
 *
 * *Honesty*: nothing he slept through may arrive wearing Eevee's own voice as
 * though she had verified it. He is asleep while the material accumulates and
 * cannot judge it as it arrives, so the brief has to say what is merely
 * reported.
 *
 * *Brevity*: a summary that enumerates is not a summary. His words, after one
 * morning of the old version — "it just doesn't stop talking about the news, it
 * gave me like 20 different things."
 *
 * The resolution is that the qualifier is said **once**, over the whole
 * unverified set, instead of once per item. Repeated per line it stops carrying
 * information and becomes the sound of a machine reading a database.
 *
 * # What is spoken in full and what is counted
 *
 * Anything needing a decision is read out completely — that half is not
 * summarizable, because a decision he is not told about is a decision made for
 * him. Everything else is background: named while there are one or two of them,
 * counted past that, with an offer to go through the rest. Counting is a true
 * statement about a night and it leaves him the choice; enumerating spends his
 * attention on stories he never asked about.
 */

import type { NightSummary } from "./quietHours";

export interface NightBriefSegment {
  id: string;
  sceneId: string;
  text: string;
}

/** Above this many background items, Eevee counts them instead of listing. */
export const NAMED_BACKGROUND_LIMIT = 2;

export function nightBriefLines(summary: NightSummary): string[] {
  const lines: string[] = [];

  // Every decision, in full. This is the half that cannot be shortened.
  for (const item of summary.needs_owner) {
    lines.push(item.text);
  }

  const background = [...summary.handled, ...summary.informational];
  if (background.length > 0) {
    const unverified = background.filter(
      (item) => item.trust === "untrusted_external",
    ).length;
    if (background.length <= NAMED_BACKGROUND_LIMIT) {
      for (const item of background) lines.push(item.text);
      if (unverified > 0) {
        // One qualifier covering them, rather than one glued to each.
        //
        // A FACT for her to render, not a sentence for her to read. This was
        // literal spoken text — "That one came off a feed, so take it as
        // reported rather than checked." — said verbatim every morning it
        // applied, which is the canned phrasing the owner cannot stand.
        // `nightSummaryBrief` hands these lines to the model; see there.
        lines.push(
          unverified === background.length
            ? "All of that background came off feeds and is unverified."
            : `${unverified} of those came off feeds and are unverified.`,
        );
      }
    } else {
      const caveat = unverified === background.length
        ? ", none of it verified"
        : unverified > 0
          ? `, ${unverified} of them unverified`
          : "";
      const [lead] = background;
      lines.push(
        `${background.length} other things came through overnight${caveat}.`
          + ` The first was ${lead.text}`,
      );
      lines.push("The rest are there if you want them.");
    }
  }

  if (summary.dropped > 0) {
    lines.push(`${summary.dropped} more were dropped once the night's log filled.`);
  }
  return lines;
}

/** The brief as the segments the speech queue consumes. */
export function nightSummarySegments(summary: NightSummary): NightBriefSegment[] {
  return [
    { id: "night-summary", sceneId: "night", text: `Overnight: ${summary.headline}` },
    ...nightBriefLines(summary).map((text, index) => ({
      id: `night-summary-${index}`,
      sceneId: "night",
      text,
    })),
  ];
}

/**
 * The night as FACTS for her to say in her own words.
 *
 * # Why this exists beside `nightSummarySegments`
 *
 * That function returns finished sentences and they were spoken verbatim:
 * "Overnight: …", "That one came off a feed, so take it as reported rather
 * than checked.", "Say the word and I'll go through the rest." Heard every
 * morning it applied, in her voice, written here rather than by her — the
 * same defect as the thirteen tool-bridge lines, on the one surface the owner
 * hears first thing.
 *
 * The rules the module header defends are not phrasing rules, they are content
 * rules: anything needing a decision is stated in full, unverified material is
 * qualified ONCE over the whole set rather than per item, and background past
 * two is counted rather than enumerated. All three survive here, because they
 * decide what is in this brief. What she is no longer told is how to word it.
 *
 * `nightSummarySegments` stays for the fallback path — a night brief in her
 * own words needs a model, and a morning where that call fails should still
 * tell him what happened rather than nothing.
 */
export function nightSummaryBrief(summary: NightSummary): string {
  return [
    "This is the overnight brief, and he has just opened the app.",
    "Say it in your own words, as one short spoken passage. These are the",
    "facts and the only facts — do not add, soften, or invent any of them,",
    "and do not read them back as a list.",
    "",
    `Headline: ${summary.headline}`,
    ...nightBriefLines(summary).map((line) => `- ${line}`),
  ].join("\n");
}
