//! The gate that lets a small model touch Eevee's words without touching her facts.
//!
//! # Why this has to exist before the speaker does
//!
//! The owner asked for two body parts: a frontier model that thinks, and a
//! local fine-tune that speaks. The architecture is sound and the risk is
//! entirely in one place — the speaker is the *last* thing before his ears, so
//! anything it gets wrong, he hears as fact.
//!
//! That risk is not hypothetical. Asked "Anything overnight?" with no data at
//! all, the trained 3B adapter produced *"I've been up since 1:00, and the last
//! update was at 11:40"* — two invented times, delivered in Eevee's cadence.
//! A number said in this voice carries her authority, and everything else in
//! this codebase is arranged so she never states one she did not look up.
//!
//! So the speaker never gets the last word. It gets a *proposal*, and this
//! module decides whether the proposal is allowed to be spoken.
//!
//! # Both directions matter, and the second one more
//!
//! The obvious check is that nothing was lost — a rewrite that drops "00:14"
//! leaves him without the fact he needed.
//!
//! The check that actually protects him is the other one: nothing may be
//! *added*. A styled line containing a figure the source never mentioned is a
//! fabrication, and it is worse than a dropped one, because a missing fact
//! sounds like a missing fact whereas an invented one sounds like knowledge.
//!
//! # Why this is deterministic and not a model
//!
//! A verifier that can hallucinate is not a verifier. This is string
//! comparison: extract the protected tokens from both sides, compare the sets,
//! reject on any difference. It cannot be argued with, it costs microseconds,
//! and it fails toward the source text — which is always safe, because the
//! source is what the frontier model actually said.

use std::collections::BTreeSet;

/// Why a styled proposal was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GuardVerdict {
    /// Safe to speak.
    Accepted,
    /// The styled text lost something the owner needed.
    Dropped(BTreeSet<String>),
    /// The styled text asserts something the source never did.
    Invented(BTreeSet<String>),
    /// Nothing usable came back.
    Empty,
}

impl GuardVerdict {
    pub fn accepted(&self) -> bool {
        matches!(self, Self::Accepted)
    }
}

/// Characters that may sit inside a protected token without ending it.
///
/// Deliberately generous: `00:14`, `19.5`, `db-1`, `4.8-opus`, `HEAD@{4}` and
/// `trykaira.ai` are all single facts, and splitting any of them would let a
/// rewrite alter half of one while the halves still "appear" in the output.
fn is_token_body(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_' | '/' | '@' | '{' | '}' | '%')
}

/// Every token that carries a digit, normalized for comparison.
///
/// Digit-bearing rather than "numeric": `db-1`, `M6.1`, `HEAD@{4}` and `4.8`
/// are all facts a rewrite must not touch, and none of them parses as a number.
/// Anything without a digit is prose, and prose is exactly what the speaker is
/// *supposed* to be free to change.
pub fn protected_tokens(text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let mut current = String::new();
    for c in text.chars() {
        if is_token_body(c) {
            current.push(c);
        } else {
            take(&mut current, &mut tokens);
        }
    }
    take(&mut current, &mut tokens);
    tokens
}

fn take(current: &mut String, tokens: &mut BTreeSet<String>) {
    if current.chars().any(|c| c.is_ascii_digit()) {
        // Trailing punctuation is sentence structure, not part of the fact:
        // "00:14." and "00:14" are the same figure, and a rewrite is allowed to
        // move it to the end of a sentence.
        let trimmed = current.trim_end_matches(['.', ':', '-', '/', '%']);
        if !trimmed.is_empty() {
            tokens.insert(trimmed.to_ascii_lowercase());
        }
    }
    current.clear();
}

/// Decide whether a styled proposal may be spoken in place of the source.
///
/// `source` is what the frontier model said — the text known to be grounded.
/// `styled` is the speaker's proposal. Returning anything but
/// [`GuardVerdict::Accepted`] means the caller speaks the source instead, which
/// is always correct and merely less stylish.
pub fn inspect(source: &str, styled: &str) -> GuardVerdict {
    if styled.trim().is_empty() {
        return GuardVerdict::Empty;
    }
    let from_source = protected_tokens(source);
    let from_styled = protected_tokens(styled);

    let invented: BTreeSet<String> = from_styled.difference(&from_source).cloned().collect();
    // Checked first, and reported first, because it is the failure that reaches
    // him as confident knowledge rather than as an obvious gap.
    if !invented.is_empty() {
        return GuardVerdict::Invented(invented);
    }
    let dropped: BTreeSet<String> = from_source.difference(&from_styled).cloned().collect();
    if !dropped.is_empty() {
        return GuardVerdict::Dropped(dropped);
    }
    GuardVerdict::Accepted
}

/// The text to actually speak: the styled proposal if it is safe, else the source.
///
/// The whole contract in one function, so no caller can accidentally use a
/// proposal it did not check.
pub fn choose<'a>(source: &'a str, styled: &'a str) -> (&'a str, GuardVerdict) {
    let verdict = inspect(source, styled);
    if verdict.accepted() {
        (styled.trim(), verdict)
    } else {
        (source, verdict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(values: &[&str]) -> BTreeSet<String> {
        values.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn a_faithful_restyle_is_accepted() {
        let source = "I checked the pipeline. The production deploy token expired at 00:14 \
                      last night, which is why the last three attempts failed.";
        let styled = "Deploy token expired at 00:14. That's the three failures.";
        assert_eq!(inspect(source, styled), GuardVerdict::Accepted);
    }

    #[test]
    fn an_invented_figure_is_refused() {
        // The exact failure the trained adapter produced unprompted.
        let source = "Nothing needs you.";
        let styled = "I've been up since 1:00, and the last update was at 11:40.";
        match inspect(source, styled) {
            GuardVerdict::Invented(tokens) => {
                assert!(tokens.contains("1:00"));
                assert!(tokens.contains("11:40"));
            }
            other => panic!("fabrication was not caught: {other:?}"),
        }
    }

    #[test]
    fn a_dropped_figure_is_refused() {
        let source = "RSS peaked at 19.5 GB and throughput fell to 2.41 clips per second.";
        let styled = "Memory peaked and throughput fell.";
        assert_eq!(
            inspect(source, styled),
            GuardVerdict::Dropped(set(&["19.5", "2.41"]))
        );
    }

    #[test]
    fn rounding_a_figure_counts_as_inventing_one() {
        // "just after midnight" for 00:14 is the friendly-sounding corruption
        // that a style model is most likely to produce, and the one most likely
        // to send him to the wrong place.
        let source = "The token expired at 00:14.";
        let styled = "The token expired at 00:15.";
        assert!(!inspect(source, styled).accepted());
    }

    #[test]
    fn identifiers_that_are_not_numbers_are_still_protected() {
        // Losing "db-3" turns a correction into a vague disagreement, and
        // swapping it turns it into a wrong one.
        let source = "Prod is on db-1, staging moved to db-3 in April.";
        assert!(!inspect(source, "Prod is on db-1, staging moved in April.").accepted());
        assert!(!inspect(source, "Prod is on db-1, staging moved to db-4 in April.").accepted());
        assert!(
            inspect(
                source,
                "Different box — db-1 for prod, db-3 for staging since April."
            )
            .accepted()
        );
    }

    #[test]
    fn prose_may_change_freely() {
        // The entire point: the speaker is meant to rewrite the words. Only
        // facts are frozen.
        let source = "Of course. It appears that the build has completed successfully.";
        let styled = "Build passed.";
        assert_eq!(inspect(source, styled), GuardVerdict::Accepted);
    }

    #[test]
    fn punctuation_and_case_do_not_count_as_a_change() {
        let source = "It finished at 3:12.";
        assert!(inspect(source, "3:12, and nothing needs you").accepted());
        let source = "Check HEAD@{4} from 15:41.";
        assert!(inspect(source, "head@{4} from 15:41 — one moment.").accepted());
    }

    #[test]
    fn a_domain_survives_intact_or_not_at_all() {
        // "trykaira.ai" carries a digit-free name but the version-like shape is
        // common; assert the behaviour rather than assume it.
        let source = "Straight to trykaira.ai, no staging hop.";
        assert!(inspect(source, "Straight to trykaira.ai. No staging hop.").accepted());
    }

    #[test]
    fn an_empty_proposal_is_refused() {
        assert_eq!(inspect("Build passed.", "   "), GuardVerdict::Empty);
    }

    #[test]
    fn choose_falls_back_to_the_grounded_text() {
        let source = "The token expired at 00:14.";
        let (spoken, verdict) = choose(source, "It expired around midnight.");
        // Falling back is always safe: the source is what the frontier model
        // actually said, and it is merely less stylish.
        assert_eq!(spoken, source);
        assert!(!verdict.accepted());

        let (spoken, verdict) = choose(source, "Expired at 00:14.");
        assert_eq!(spoken, "Expired at 00:14.");
        assert!(verdict.accepted());
    }

    #[test]
    fn percentages_and_units_are_held() {
        let source = "Disk hit 94 percent and margin is 22%.";
        assert!(inspect(source, "94 percent on disk, margin 22%.").accepted());
        assert!(!inspect(source, "Disk is nearly full, margin is 22%.").accepted());
    }

    #[test]
    fn the_guard_is_symmetric_about_nothing() {
        // A styled line identical to the source always passes; this is the
        // degenerate case a caller relies on when the speaker declines to act.
        for text in [
            "Build passed.",
            "The token expired at 00:14.",
            "db-1, db-3, 19.5 GB, 2.41 clips/s, HEAD@{4}",
        ] {
            assert_eq!(inspect(text, text), GuardVerdict::Accepted, "{text}");
        }
    }
}
