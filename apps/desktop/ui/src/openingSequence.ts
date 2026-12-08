/**
 * What she says when he opens the app, in the order he asked for it.
 *
 * # His words, latest first
 *
 * > "It's talking for way too long. It should just be a simple order.
 * > 1. greeting (hey boss, *rest of the greeting*), 2. any updates with the
 * > shopify app (applicable in the future), updates with the youtube channel,
 * > and updates with any other thing I have that I need her to monitor in the
 * > future 3. Any PRESSING news only happening in the united states. Pressing
 * > meaning 'You should definitely know about this' instead of 'Nice to know
 * > when you view the news later'."
 *
 * That cut the shape from four beats to three. The four had been greeting,
 * overnight rundown, what she took care of, and suggestions for the day, and
 * two of those were the problem: an "overnight rundown" is the news he
 * explicitly does not want at the door, and "suggestions for the day" was her
 * talking because a slot existed.
 *
 * # Why two of the cut beats came back, and what changed about them
 *
 * Read the paragraph above on its own and the conclusion is "this opening has
 * three beats and anything else is bloat". That is the wrong lesson, and it has
 * now been drawn twice, so it is written down here rather than left implied.
 *
 * What he objected to was never the number of beats. It was beats that spend
 * his attention without changing what he does next. Both returning beats came
 * back by his own example, and both came back structurally different:
 *
 *   * "what she took care of" is now `overnight`, which COUNTS what merely
 *     worked and names only what failed. The deleted version read a list.
 *   * "suggestions for the day" is now the closing recommendation, which may
 *     only recommend against material already raised in this same opening, and
 *     ends by handing him the floor. The deleted version suggested because it
 *     was time to suggest.
 *
 * His example of the assistant he wants is long — seven facts, a recommendation
 * and a question — and it is not bloated, because every line of it carries a
 * number or a decision. Length is not the test. "Does this change what he does
 * next" is the test.
 *
 * # Why beats are omitted rather than filled
 *
 * A beat with nothing behind it is skipped. Most mornings nothing he monitors
 * has moved and nothing in the country needs him before coffee, and on those
 * mornings the correct opening is one sentence. Inventing material so a beat
 * has something in it is the failure this project bans everywhere else — and
 * it is the failure the closing recommendation is most exposed to, which is
 * why it is gated on the rest of the opening having said something at all.
 */

import type { SpeechRequest } from "./speechQueue";

/** One thing he has asked her to keep an eye on. */
export interface MonitoredProperty {
  /** What he calls it: "the YouTube channel", "the Shopify app". */
  name: string;
  /**
   * What changed, in one line. Omit the property entirely when nothing did —
   * "no change" is not an update, and four of them is the wall of talk he is
   * objecting to.
   */
  update: string;
}

/** What the opening is built from. */
export interface OpeningFacts {
  /** His name or title, as she addresses him. */
  address: string;
  /** Roughly what time it is, for the greeting to be right. */
  hour: number;
  /**
   * The things he watches that have actually moved.
   *
   * A list rather than named fields, because he named the shape and said the
   * membership will grow: "the shopify app (applicable in the future) ... and
   * any other thing I have that I need her to monitor in the future". Adding
   * one is then a line where the data comes from, not a change here.
   */
  monitors: readonly MonitoredProperty[];
  /**
   * Stories that cleared the pressing bar, already filtered. Empty on almost
   * every open, and that is the intended behaviour — see `pressingNews`.
   */
  pressing: readonly string[];
  /**
   * What remains of today, off his real calendar. Empty when the day is free,
   * when the calendar grant has not been given yet, or when the facts fetch
   * lost its race against the greeting — all three read the same way on
   * purpose: the beat is simply absent.
   */
  schedule?: readonly ScheduleBlock[];
  /**
   * The list that survived the night: reminders already due and still not
   * done. His own request named the register — "I made a list of tasks you
   * dodged yesterday. Unfortunately for you, it survived the night."
   */
  carried?: readonly string[];
  /**
   * The day as SHE planned it — the markdown of today's note from her own
   * `plans/` folder, when the drafter has written one. This is the difference
   * between a narrator and a chief of staff: with a plan, the walk is hers
   * ("I moved the run earlier"); without one, the calendar walk below is the
   * fallback voice.
   */
  plan?: string;
  /**
   * What her deputies actually settled while he was gone.
   *
   * # Why this beat came back after being deleted
   *
   * The four-beat opening had "what she took care of" and it was cut, for a
   * good reason recorded above: it was talking because a slot existed.
   *
   * He then asked for it back, by example, describing the assistant he wants:
   * "you received 16 customer emails, I resolved 13 automatically... since you
   * already approved that direction, I handed it to Tom, and he's prepared a
   * fix that's shipping now."
   *
   * Both things he said are true, and the difference between them is not
   * whether the beat exists — it is ENUMERATION. The deleted version read a
   * list. The one he asked for states a count and then spends its words on the
   * one item that changes what he does next. Same beat, a tenth the length.
   *
   * So the rule here is the same one `nightBrief` already reached from the
   * other direction: count what merely worked, name only what he has to act on.
   */
  overnight?: readonly OvernightJob[];
}

/** One job that finished while he was away. */
export interface OvernightJob {
  /** Stable cursor and dedupe identity from the durable deputy ledger. */
  job_id?: string;
  /** What it was set to do. */
  objective: string;
  /** True when she started it herself rather than being asked. */
  hers: boolean;
  /** Whether it actually succeeded. */
  worked: boolean;
  /** Present when the worker returned prose instead of the required result receipt. */
  verification?: "unverified" | null;
  /** Settlement time used to avoid replay after a UI or app restart. */
  finished_at_unix_ms?: number;
  /** What it found or why it failed. Absent when the job recorded neither. */
  outcome?: string | null;
}

/** One block of his day, as the calendar has it. */
export interface ScheduleBlock {
  title: string;
  starts_at_unix_ms: number;
  ends_at_unix_ms?: number;
}

/** "morning" / "afternoon" / "evening", from the hour. */
export function timeOfDay(hour: number): string {
  if (hour < 12) return "morning";
  if (hour < 18) return "afternoon";
  return "evening";
}

/**
 * The opening, as queued speech requests in his order.
 *
 * Each is an instruction to her rather than a script to read: the words stay
 * hers, the ORDER and the CONTENT are his.
 */
export function buildOpening(facts: OpeningFacts): SpeechRequest[] {
  const beats: SpeechRequest[] = [];

  // 1. "Hey Boss, (a little greeting)". Always — it is how he asked to be met,
  //    and it is the one beat that needs no material behind it.
  beats.push({
    kind: "greeting",
    openingReceiptPart: "greeting",
    sequence: 0,
    brief:
      `Greet him. Start with "Hey ${facts.address}" and add a short, warm ` +
      `${timeOfDay(facts.hour)} greeting in your own words. One sentence, ` +
      `nothing else — no status, no news, no offer to help. The rest follows ` +
      `separately.`,
  });

  // 2. The things he watches, and only the ones that moved.
  if (facts.monitors.length > 0) {
    beats.push({
      kind: "night-summary",
      openingReceiptPart: "monitors",
      sequence: 1,
      brief:
        `Tell him what changed on the things he watches. Only these, one short ` +
        `sentence each, and nothing you were not told:\n`
        + facts.monitors
          .map((monitor) => `- ${monitor.name}: ${monitor.update}`)
          .join("\n")
        + `\nNo preamble and no summary line — go straight into them.`,
    });
  }

  // 2.2 What she settled overnight. Counted, never enumerated.
  const overnight = facts.overnight ?? [];
  if (overnight.length > 0) {
    const unverified = overnight.filter((job) => job.verification === "unverified");
    const failed = overnight.filter((job) => !job.worked && job.verification !== "unverified");
    const worked = overnight.filter((job) => job.worked);
    // Only failures get their text. A success he never asked about is a number;
    // a failure is the thing that changes what he does next, and it arrives
    // with its reason because "it failed" alone is banned everywhere else here.
    // Capped, for the same reason the successes are counted rather than read.
    //
    // Checked against his real state before this shipped: thirty-six failures
    // were eligible in one morning. One line each is a two-minute recitation
    // of bad news at the door — this beat would have become the loudest thing
    // in the opening, which is precisely backwards.
    //
    // Three, matching `nightBrief`'s `NAMED_BACKGROUND_LIMIT` reasoning: enough
    // that a real morning's problems are named, few enough that he is told
    // rather than read to. The rest are counted, and counting is a true
    // statement he can act on — "and eleven others" is an invitation to ask.
    const NAMED_FAILURE_LIMIT = 3;
    const named = failed
      .slice(0, NAMED_FAILURE_LIMIT)
      .map((job) => `- ${job.objective}${job.outcome ? ` — ${job.outcome}` : ""}`)
      .join("\n")
      + (failed.length > NAMED_FAILURE_LIMIT
        ? `\n(and ${failed.length - NAMED_FAILURE_LIMIT} other failures — say the count, do not list them)`
        : ``);
    beats.push({
      kind: "night-summary",
      openingReceiptPart: "overnight",
      // Between the monitors (1) and the pressing news (2). Fractional rather
      // than renumbering the beats around it: `sequence` is only ever used as a
      // sort key, and shifting the existing numbers would edit beats this
      // change has no business touching.
      sequence: 1.5,
      brief:
        `Say what you handled while he was away. ONE short sentence for the `
        + `count, then only the ones that need him.\n`
        + `Finished and fine: ${worked.length}`
        + (worked.length > 0
          ? ` (${worked.filter((job) => job.hers).length} you started yourself)`
          : ``)
        + `.\n`
        + (unverified.length > 0
          ? `Completion not established: ${unverified.length}; do not call these done or failed.\n`
          : ``)
        + (failed.length > 0
          ? `Did not work, and he needs these — say what each was and why it `
            + `failed, one line each, no softening:\n${named}\n`
          : unverified.length > 0
            ? `No verified failure is recorded; do not invent one.\n`
            : `Nothing failed, so do not invent a caveat.\n`)
        + `Do not read the finished ones out. Do not summarise this back as a `
        + `list. If everything worked, this beat is one sentence and then you `
        + `move on.`,
    });
  }

  // 2.5 The day, walked. This is the beat he asked for by example — the
  //     assistant that says "at 9:30 we're starting deep work, at 3 you're on
  //     a run" — and it obeys the same law as every other beat: real material
  //     or silence. A free day with nothing carried is not narrated.
  const schedule = facts.schedule ?? [];
  const carried = facts.carried ?? [];
  const plan = (facts.plan ?? "").trim();
  if (plan !== "") {
    beats.push({
      kind: "schedule",
      openingReceiptPart: "schedule",
      sequence: 3,
      brief:
        `Walk him through the day YOU planned. This is your plan — you wrote ` +
        `it, so own it: "I've planned...", "I moved...", "I put..." — never ` +
        `"your calendar says". Times spoken the way a person says them, one ` +
        `line per block, the one-line whys kept where the plan has them. If ` +
        `something is carried from yesterday, say plainly that it survived ` +
        `the night — dry is fine, guilt is not. Nothing that is not in the ` +
        `plan below, and finish by starting him on the first block, not by ` +
        `asking what he would like.\nThe plan:\n${plan}`,
    });
  } else if (schedule.length > 0 || carried.length > 0) {
    const blocks = schedule
      .map((block) => {
        const at = new Date(block.starts_at_unix_ms);
        const hh = at.getHours();
        const mm = at.getMinutes().toString().padStart(2, "0");
        return `- ${hh}:${mm} — ${block.title}`;
      })
      .join("\n");
    beats.push({
      kind: "schedule",
      openingReceiptPart: "schedule",
      sequence: 3,
      brief:
        `Walk him through what is left of today, in order, with the times — ` +
        `"At 9:30..." — one line per block, and only these blocks:\n${blocks || "(nothing scheduled)"}\n`
        + (carried.length > 0
          ? `These are carried over — already due and still not done. Fold them ` +
            `into the day rather than reading a list, and say plainly that they ` +
            `survived the night. Dry is fine; guilt is not. Only these:\n`
            + carried.map((line) => `- ${line}`).join("\n") + `\n`
          : ``)
        + `Have a view where one is earned — which block is the day's real work, ` +
        `what to watch out for, what does not fit — and none where it is not. ` +
        `Speak times the way a person does. Do not invent blocks, do not pad: ` +
        `if the day is one meeting, the day is one meeting. Finish by starting ` +
        `him on the first thing, not by asking what he would like.`,
    });
  }

  // 3. Only what he must know now. Almost always absent.
  if (facts.pressing.length > 0) {
    beats.push({
      kind: "work-noticed",
      openingReceiptPart: "pressing",
      sequence: 2,
      brief:
        `There is news in the United States he should know about before he ` +
        `starts. Give it in one or two sentences — what happened and why it ` +
        `matters to him, nothing else. Only these:\n`
        + facts.pressing.map((line) => `- ${line}`).join("\n")
        + `\nDo not add context you were not given, and do not offer to read ` +
        `him more news.`,
    });
  }

  // 4. What to do first, and one question. Always last, and only when the
  //    opening actually carried something.
  //
  // # Why this beat is back
  //
  // "suggestions for the day" was one of the two beats cut from the original
  // four, recorded above as "her talking because a slot exists". That reason
  // was right about what it was cutting: a suggestion beat with nothing behind
  // it invents work to fill itself.
  //
  // He asked for it back by example, describing the assistant he wants: "My
  // recommendation for today is to review the back-end PR, keep leaning into
  // the street interview ad angle, and have scout research the next set of
  // organic content angles to test. What would you like me to handle first?"
  //
  // The difference between that and the beat that was cut is that his version
  // recommends against MATERIAL — a PR that exists, an ad angle that is
  // measurably working — and it hands the floor back. The cut version
  // suggested because it was time to suggest.
  //
  // So the guard is the same one every other beat here obeys, and it is the
  // reason this is computed from `beats.length` rather than from a new fact:
  // a recommendation is a view ABOUT what she just told him, so a morning
  // where she told him nothing has nothing to recommend, and stays one
  // sentence long. Nothing here reaches for new data — this beat costs no
  // latency, which is the whole reason the opening can be spoken at once.
  const carriedAnything = beats.some(
    (beat) => beat.openingReceiptPart !== "greeting",
  );
  if (carriedAnything) {
    beats.push({
      kind: "recommendation",
      openingReceiptPart: "recommendation",
      sequence: 5,
      brief:
        `Close it out. Recommend what he should do first — at most three ` +
        `things, one short clause each, drawn ONLY from what you have just ` +
        `told him in this opening. A recommendation is a view: say which one ` +
        `you would start with and why, in the same breath. Do not restate the ` +
        `brief, do not recommend anything you did not just raise, and do not ` +
        `invent work so the beat has three items — one real recommendation is ` +
        `better than three padded ones. Then hand him the floor with a single ` +
        `short question about what he wants you to take first. One question, ` +
        `at the very end, and nothing after it.`,
    });
  }

  return beats;
}
