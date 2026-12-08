/**
 * Did the wake moment actually contain her name?
 *
 * # Why this exists, and why it only logs today
 *
 * `hey_friday.onnx` is a keyword spotter, and a keyword spotter hears cadence
 * rather than words. Measured on 2026-08-02 through
 * `tools/wake-sidecar/evaluate.sh`, at the shipped 0.66 threshold, all of these
 * fire it:
 *
 *     0.9862  hey Eevee        <- the real one
 *     0.9852  stay Eevee
 *     0.9817  they fried it
 *     0.9601  they drive it
 *     0.9418  they tried it
 *     0.8620  make Eevee
 *     0.7286  played Eevee
 *
 * while "obey Eevee" scores 0.16 and "hey Riley" 0.16 — so it is neither the
 * word "Eevee" nor the word "hey", it is the rhythm.
 *
 * The bare-`Eevee` phrase has a second layer for exactly this: it arms the
 * microphone silently and `classify_wake_intent` decides from what he actually
 * said. `HeyEevee` deliberately skips that — `responds_unprompted()` is true —
 * because the whole point of the phrase is that she answers without having to
 * be justified. Which means today, "they tried it" spoken near the machine
 * wakes her and she answers.
 *
 * Raising the threshold cannot fix it: "stay Eevee" at 0.9852 beats the
 * quietest genuine "hey, Eevee" at 0.8227. Nothing separates them acoustically.
 *
 * What would fix it is this function, used as a gate: the transcript of the
 * wake moment has to contain the phrase, or she stands down silently. It is NOT
 * a gate yet, and that is deliberate — it depends on the pre-roll reliably
 * carrying the wake word on HIS microphone, and turning it on before that is
 * measured risks making her deaf, which is far worse than answering the
 * occasional stray sentence. So the caller logs the disagreement instead, and
 * the log is the evidence that turns it into a gate.
 */

/** Tokens that count as having heard her name. */
const WAKE_TOKENS = ["eevee", "eevees", "frida", "eevee's"];

/**
 * Whether this transcript looks like the wake phrase was really said.
 *
 * Deliberately generous. A transcriber that heard "hey Frida" or "Eevee," has
 * heard her name; the question here is only whether the sound the detector
 * fired on was HER NAME AT ALL, not whether he addressed her — that is
 * `classify_wake_intent`'s job, one layer down.
 *
 * An empty transcript returns `true`, not `false`. Silence after a wake is the
 * ordinary case — the pre-roll may not have reached the transcriber, or he
 * simply has not spoken yet — and treating "no evidence" as "evidence of a
 * false accept" is how a gate becomes a mute button.
 */
export function wakeWordHeardIn(transcript: string): boolean {
  const normalised = transcript
    .toLowerCase()
    .replace(/[^a-z0-9'\s]/g, " ")
    .trim();
  if (!normalised) return true;
  const words = normalised.split(/\s+/);
  return words.some((word) => WAKE_TOKENS.includes(word));
}
