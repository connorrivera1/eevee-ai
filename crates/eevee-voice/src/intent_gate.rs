//! Was she actually being spoken to?
//!
//! # This module is a consequence of the wake model's vocabulary, not of her name
//!
//! She is called Eevee. Nothing in this file is, and that is deliberate: the
//! bare-word detector shipped today is a classifier trained on the spoken word
//! **"Friday"**, and renaming the application did not retrain it. So the token
//! this reasons about is the one the microphone actually produces, and it stays
//! that way until a model trained on "Eevee" replaces it.
//!
//! When that happens, this whole module should be **deleted**. Its entire
//! reason for existing is that "Friday" is an ordinary English word — it turns
//! up constantly in speech about the calendar, "I'll send it Friday", "see you
//! Friday", "the Friday deploy" — so a wake on it alone is a coin toss.
//! "Eevee" is nobody's weekday. The ambiguity does not need managing once the
//! name stops colliding with the calendar; it simply stops existing, which is
//! the best available outcome and the real prize in the rename.
//!
//! Until then, everything below still earns its place.
//!

/// What to do about an utterance that woke her on the bare word.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeIntent {
    /// She was addressed. Answer normally.
    Addressed,
    /// She was not, as far as anything here can tell. Go back to sleep without
    /// making a sound, and without leaving a trace he has to notice.
    Overheard,
}

impl WakeIntent {
    pub const fn should_answer(self) -> bool {
        matches!(self, Self::Addressed)
    }
}

/// The word the shipped bare-word model is trained to hear.
///
/// Her name is Eevee; this is not. See the module header — a wake phrase is a
/// trained classifier, not a string, and this constant tracks the model on disk
/// rather than the product. It changes when the model is retrained.
const WAKE_TOKEN: &str = "friday";

/// Words that make "Friday" a day rather than a name.
///
/// Checked immediately before the wake word. "On Friday", "by Friday", "since
/// Friday" — in every one of these the next word cannot be a request to her.
const DAY_PREPOSITIONS: [&str; 12] = [
    "on", "by", "until", "till", "since", "before", "after", "this", "next", "last", "every",
    "from",
];

/// Phrases where "Friday" is being talked *about*, not talked *to*.
const CALENDAR_CONTEXT: [&str; 8] = [
    "see you",
    "talk to you",
    "catch you",
    "due",
    "deadline",
    "meeting",
    "deploy",
    "shipped",
];

/// Openers that are unambiguously a request to an assistant.
///
/// Deliberately not exhaustive — this is the "yes" list, and anything not on it
/// falls through to the silent default. Adding to it is how the gate is made
/// more permissive, one demonstrated phrase at a time.
const REQUEST_OPENERS: [&str; 22] = [
    "what",
    "what's",
    "whats",
    "when",
    "where",
    "who",
    "why",
    "how",
    "which",
    "can you",
    "could you",
    "would you",
    "will you",
    "are you",
    "do you",
    "tell me",
    "show me",
    "give me",
    "remind me",
    "play",
    "open",
    "stop",
];

/// Words that are a request to her wherever they appear in a short utterance.
const IMPERATIVE_VERBS: [&str; 14] = [
    "remind", "schedule", "cancel", "pause", "resume", "skip", "search", "find", "check", "read",
    "write", "send", "call", "set",
];

fn normalise(text: &str) -> String {
    text.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|character| {
            character.is_alphanumeric() || character.is_whitespace() || *character == '\''
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Decide whether a bare-`Friday` wake was addressed to her.
///
/// # What `utterance` actually is
///
/// Whatever the transcriber heard around the wake. Crucially it may or may not
/// contain the word "Friday", and the original version of this function
/// required it — which made the whole feature dead on arrival.
///
/// The reason is timing. The detector fires on the sound of her name, and the
/// transcription socket is only opened *after* that: three IPC round-trips, a
/// WebSocket handshake, `getUserMedia` and an audio worklet. By the time a
/// microphone is hot, "Friday" is hundreds of milliseconds in the past. So the
/// first transcript is "what's the weather", not "Friday, what's the weather" —
/// the token search found nothing, took the not-a-request branch, and stood
/// down. Every single time.
///
/// Verified before the fix: `classify("what's the weather")`,
/// `classify("can you check the build")` and `classify("remind me to eat")` all
/// returned `Overheard`.
///
/// So both shapes are handled. When the word IS present the surrounding words
/// decide, which is what separates "see you Friday" from "Friday, what's the
/// weather". When it is ABSENT the whole utterance is treated as what he said
/// after being woken, and judged on its own.
pub fn classify(utterance: &str) -> WakeIntent {
    let text = normalise(utterance);
    if text.is_empty() {
        // Woke on something, transcribed nothing. Silence is the only honest
        // response to that.
        return WakeIntent::Overheard;
    }

    let words: Vec<&str> = text.split(' ').collect();
    let Some(position) = words
        .iter()
        .position(|word| word.trim_end_matches("'s") == WAKE_TOKEN)
    else {
        // No "Friday" in the transcript — the ordinary case, because the
        // microphone opens after the wake. Judge what he said on its own.
        return classify_request(&words);
    };

    // "Friday's" is possessive or contracted, and neither is how he addresses
    // her: "Friday's meeting", "Friday's the deadline".
    if words[position].ends_with("'s") {
        return WakeIntent::Overheard;
    }

    // A preposition immediately before makes it a date, whatever follows.
    if position > 0 && DAY_PREPOSITIONS.contains(&words[position - 1]) {
        return WakeIntent::Overheard;
    }

    let before = words[..position].join(" ");
    if CALENDAR_CONTEXT
        .iter()
        .any(|phrase| before.contains(phrase))
    {
        return WakeIntent::Overheard;
    }

    let after: Vec<&str> = words[position + 1..].to_vec();
    classify_request(&after)
}

/// Is this sequence of words a request to an assistant?
///
/// Used both for the words after her name and, when the microphone opened too
/// late to catch the name at all, for the whole utterance.
fn classify_request(words: &[&str]) -> WakeIntent {
    if words.is_empty() {
        // Her name and nothing else, or nothing at all. Answering means saying
        // "yes?" to a room that may not have addressed her.
        return WakeIntent::Overheard;
    }

    let rest = words.join(" ");

    if REQUEST_OPENERS
        .iter()
        .any(|opener| rest == *opener || rest.starts_with(&format!("{opener} ")))
    {
        return WakeIntent::Addressed;
    }

    if words.iter().any(|word| IMPERATIVE_VERBS.contains(word)) {
        return WakeIntent::Addressed;
    }

    // Everything else. The bias, stated once and applied here: when it cannot
    // tell, it stays quiet.
    WakeIntent::Overheard
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addressed(utterance: &str) {
        assert_eq!(
            classify(utterance),
            WakeIntent::Addressed,
            "should have answered: {utterance:?}"
        );
    }

    fn overheard(utterance: &str) {
        assert_eq!(
            classify(utterance),
            WakeIntent::Overheard,
            "should have stayed silent: {utterance:?}"
        );
    }

    #[test]
    fn a_request_that_runs_on_from_her_name_is_answered() {
        // Nobody pauses after the wake word. This is what it actually sounds
        // like, and it is the case the whole feature exists for.
        addressed("Friday what's the weather");
        addressed("Friday, open the map");
        addressed("Friday remind me to eat something");
        addressed("Friday can you check the build");
        addressed("Friday how long have I been at this");
        addressed("Friday play something");
    }

    #[test]
    fn the_calendar_day_never_wakes_her() {
        // Every one of these is a sentence he would say to another person in a
        // room she is listening in.
        overheard("I'll send it on Friday");
        overheard("let's do it next Friday");
        overheard("this needs to be done by Friday");
        overheard("see you Friday");
        overheard("the meeting moved to Friday");
        overheard("it's been broken since Friday");
        overheard("every Friday it does this");
        overheard("we shipped it last Friday");
    }

    #[test]
    fn friday_as_a_possessive_is_a_date_not_a_name() {
        overheard("Friday's deploy broke");
        overheard("Friday's the deadline");
    }

    #[test]
    fn her_name_alone_does_not_get_an_answer() {
        // The room may not have been addressing her. She stays silent and he
        // never learns she was awake — which is the entire point of the bare
        // trigger being a silent one.
        overheard("Friday");
        overheard("  Friday  ");
    }

    #[test]
    fn an_ambiguous_sentence_gets_the_benefit_of_the_doubt_and_silence() {
        // The stated bias, pinned. A missed wake costs one repeat; a false wake
        // interrupts him mid-sentence in front of somebody else.
        overheard("Friday was a long day");
        overheard("Friday I think we're done here");
        overheard("so anyway Friday the whole thing fell over");
    }

    #[test]
    fn an_imperative_anywhere_in_a_short_utterance_counts() {
        // He does not always lead with the question word.
        addressed("Friday go and check the tests");
        addressed("Friday please cancel that reminder");
    }

    #[test]
    fn a_transcript_without_the_word_at_all_is_a_false_trigger() {
        // The detector fired and the transcriber disagreed. Answering here
        // would mean speaking into a room on the strength of nothing.
        overheard("the fridge is making that noise again");
        overheard("");
        overheard("     ");
    }

    #[test]
    fn punctuation_and_casing_do_not_change_the_answer() {
        addressed("FRIDAY, WHAT'S THE WEATHER?");
        addressed("friday... open the map!");
        overheard("See you Friday!");
    }

    #[test]
    fn the_transcript_its_caller_actually_produces_is_answered() {
        // The bug this whole feature died of. The detector fires on the SOUND
        // of her name; the transcription socket opens afterwards. So the first
        // transcript is what he said next, with no "Friday" in it anywhere.
        //
        // The original implementation searched for the token, did not find it,
        // and stood down — silently, every time, for every request. These are
        // the exact strings that returned Overheard before the fix.
        addressed("what's the weather");
        addressed("can you check the build");
        addressed("remind me to eat");
        addressed("open the map");
        addressed("how long have I been at this");
        addressed("play something");
    }

    #[test]
    fn ambient_speech_with_no_name_in_it_still_stays_silent() {
        // The other half of the same change: dropping the token requirement
        // must not turn every overheard sentence into a wake.
        overheard("I think we're done here");
        overheard("that was a long day");
        overheard("the fridge is making that noise again");
        overheard("so anyway the whole thing fell over");
        overheard("yeah exactly");
    }

    #[test]
    fn should_answer_matches_the_variant() {
        assert!(WakeIntent::Addressed.should_answer());
        assert!(!WakeIntent::Overheard.should_answer());
    }
}
