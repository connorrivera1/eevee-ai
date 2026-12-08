//! The first thing she says when he comes back.
//!
//! # Why this exists
//!
//! He described it exactly, from a clip he had seen:
//!
//! > "Good evening Boss, pulling up the app stats now [...] over the last 7
//! > days you've accumulated $4,289 in revenue and had 2,459 new downloads
//! > [...] I resolved 13 automatically [...] Since you already approved that
//! > direction, I handed it to Tom, the developer agent, and he's prepared a
//! > fix and it's being shipped out now. My recommendation for today is [...]
//! > What would you like me to handle first?"
//!
//! She was trained to deliver that and **nothing ever assembled one**. There is
//! no trigger for "he just came back", so the best-trained briefing in the world
//! had no moment to arrive in. That gap is the whole module.
//!
//! # The shape, which is not negotiable
//!
//! Acknowledge, narrate the gathering, deliver what actually happened, give a
//! recommendation, hand the wheel back. The last two matter most: a briefing
//! that ends without an opinion is a report, and he has been explicit that a
//! chief of staff who only ever asks is not one.
//!
//! # What it will not do
//!
//! It does not invent numbers. His example is full of revenue and downloads,
//! and nothing on this machine can obtain those yet — so the brief says what it
//! has and names what it cannot see, rather than producing a confident figure
//! from nowhere. A brief he cannot trust is worse than no brief.
//!
//! It also does not fire on every launch. A brief is for coming BACK — after
//! quiet hours, after a night, after a couple of days away. Delivered on every
//! window focus it becomes noise inside a day.

use std::time::Duration;

/// How long he has to have been gone for a return to be worth briefing.
///
/// Six hours rather than one: he opens and closes this app constantly during a
/// working day, and a briefing on each of those is the fastest way to make him
/// stop reading them.
pub const AWAY_LONG_ENOUGH: Duration = Duration::from_secs(6 * 60 * 60);

/// What happened while he was gone.
///
/// Deliberately all `Option` and all counts: the assembler fills what it can
/// actually establish, and anything it could not is ABSENT rather than zero.
/// "I don't have revenue wired up" and "revenue was zero" are different
/// sentences and he must never get the second when the first is true.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overnight {
    pub hours_away: u32,
    pub slots_posted: u32,
    pub slots_failed: u32,
    /// Failures she already dealt with, so he is not handed work twice.
    pub slots_recovered: u32,
    pub agents_finished: u32,
    pub agents_still_running: u32,
    /// Machine notices worth a line — from `machine_watch`.
    pub machine_notices: Vec<String>,
    /// Open items from the priorities queue.
    pub open_items: u32,
    /// Things only he can clear. These lead the recommendation.
    pub needs_him: Vec<String>,
    /// Things she has no source for. Named, never guessed at.
    pub cannot_see: Vec<String>,
}

impl Overnight {
    /// Is there enough here to be worth his attention?
    ///
    /// A brief that says "nothing happened" every morning trains him to skip
    /// it, and then he skips the one that mattered.
    pub fn worth_saying(&self) -> bool {
        self.slots_posted > 0
            || self.slots_failed > 0
            || self.agents_finished > 0
            || !self.machine_notices.is_empty()
            || !self.needs_him.is_empty()
    }

    /// The facts, in the order they should be said — as FACTS, not sentences.
    ///
    /// # Why this returns data and not prose
    ///
    /// The first version of this returned finished English: "4 videos went out
    /// and all landed." That is a canned line wearing a data structure as a
    /// coat, and he caught it immediately: "You should not LITERALLY hard code
    /// these briefings into her word for word, because then she'll just say the
    /// exact same thing every time and it's going to make me very frustrated."
    ///
    /// He is right, and it is the same mistake as the repair templates that
    /// read agent reports aloud — the moment a sentence is built here, it is
    /// built the same way forever.
    ///
    /// So this hands over labelled values and nothing else. She writes the
    /// briefing, differently every morning, because the words were never
    /// decided in Rust.
    pub fn facts(&self) -> Vec<(&'static str, String)> {
        let mut facts: Vec<(&'static str, String)> = Vec::new();

        if self.hours_away >= 24 {
            facts.push(("hours_away", self.hours_away.to_string()));
        }
        // The channel first: it is what he checks himself when she does not
        // tell him. Order here is priority, not sentence order.
        if self.slots_posted > 0 {
            facts.push(("videos_posted", self.slots_posted.to_string()));
        }
        if self.slots_failed > 0 {
            facts.push(("slots_failed", self.slots_failed.to_string()));
        }
        if self.slots_recovered > 0 {
            facts.push((
                "failures_she_already_fixed",
                self.slots_recovered.to_string(),
            ));
        }
        if self.agents_finished > 0 {
            facts.push(("agents_finished", self.agents_finished.to_string()));
        }
        if self.agents_still_running > 0 {
            facts.push((
                "agents_still_working",
                self.agents_still_running.to_string(),
            ));
        }
        for notice in &self.machine_notices {
            facts.push(("machine", notice.clone()));
        }
        if self.open_items > 0 {
            facts.push(("open_on_the_queue", self.open_items.to_string()));
        }
        for item in &self.needs_him {
            facts.push(("needs_him", item.clone()));
        }
        // Named, never omitted. Omitting a figure she cannot obtain is how a
        // brief quietly implies it is zero — and he would rather she made a
        // joke of it: "No revenue yet Boss, your app is still working on
        // putting itself together, but we'll get there."
        for gap in &self.cannot_see {
            facts.push(("no_source_wired_for", gap.clone()));
        }

        facts
    }

    /// What she would do first, and why.
    ///
    /// Anything only he can clear leads, because everything else is queued
    /// behind it and telling him about her own work first wastes the one thing
    /// the brief is for.
    pub fn recommendation(&self) -> Option<String> {
        if let Some(first) = self.needs_him.first() {
            return Some(format!(
                "The one thing waiting on you is {first}. Everything else is mine."
            ));
        }
        if self.slots_failed > self.slots_recovered {
            return Some(
                "I'd start with the slots that failed — the rest is running itself.".to_string(),
            );
        }
        if self.open_items > 0 {
            return Some("I'd take the queue while it is quiet.".to_string());
        }
        None
    }
}

/// Should a brief be delivered at all?
///
/// Three conditions, and all of them have to hold: he is back, he was gone long
/// enough for one to be useful, and something actually happened.
pub fn should_brief(
    away: Duration,
    overnight: &Overnight,
    already_briefed_this_return: bool,
) -> bool {
    !already_briefed_this_return && away >= AWAY_LONG_ENOUGH && overnight.worth_saying()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn busy_night() -> Overnight {
        Overnight {
            hours_away: 8,
            slots_posted: 4,
            slots_failed: 1,
            slots_recovered: 1,
            agents_finished: 2,
            open_items: 3,
            ..Default::default()
        }
    }

    #[test]
    fn a_quiet_night_is_not_worth_waking_up_to() {
        // "Nothing happened" every morning is how he learns to skip the one
        // that mattered.
        let quiet = Overnight {
            hours_away: 9,
            ..Default::default()
        };
        assert!(!quiet.worth_saying());
        assert!(!should_brief(Duration::from_secs(9 * 3600), &quiet, false));
    }

    #[test]
    fn stepping_away_for_lunch_does_not_earn_a_briefing() {
        assert!(!should_brief(
            Duration::from_secs(2 * 3600),
            &busy_night(),
            false
        ));
    }

    #[test]
    fn he_is_briefed_once_per_return_and_not_on_every_glance() {
        let away = Duration::from_secs(9 * 3600);
        assert!(should_brief(away, &busy_night(), false));
        assert!(!should_brief(away, &busy_night(), true));
    }

    #[test]
    fn the_channel_leads_because_it_is_what_he_checks_himself() {
        let facts = busy_night().facts();
        assert_eq!(facts[0].0, "videos_posted", "{facts:?}");
    }

    #[test]
    fn nothing_here_is_a_finished_sentence() {
        // The whole point. If this ever returns prose again she says the same
        // briefing every morning, which is the thing he asked me not to build.
        for (label, value) in busy_night().facts() {
            assert!(!label.contains(' '), "{label} is prose, not a label");
            assert!(
                value.split_whitespace().count() <= 12,
                "{label} carries a sentence: {value}"
            );
        }
    }

    #[test]
    fn a_missing_source_is_named_rather_than_implied_to_be_zero() {
        let mut night = busy_night();
        night.cannot_see = vec!["revenue".into()];
        let facts = night.facts();
        assert!(
            facts
                .iter()
                .any(|(k, v)| *k == "no_source_wired_for" && v == "revenue"),
            "{facts:?}"
        );
        // It must arrive as a GAP, never as a figure — she would rather make a
        // joke of it than imply the number is zero.
        assert!(
            !facts.iter().any(|(_, v)| v == "0" || v == "$0"),
            "{facts:?}"
        );
    }

    #[test]
    fn what_only_he_can_clear_leads_the_recommendation() {
        let mut night = busy_night();
        night.needs_him = vec!["signing the upload profile in".into()];
        let recommendation = night.recommendation().unwrap();
        assert!(recommendation.contains("signing the upload profile in"));
        assert!(recommendation.contains("Everything else is mine"));
    }

    #[test]
    fn a_clean_night_with_work_done_still_offers_a_next_step() {
        let night = Overnight {
            hours_away: 8,
            slots_posted: 8,
            open_items: 2,
            ..Default::default()
        };
        assert!(night.recommendation().is_some());
    }

    #[test]
    fn recovered_failures_are_not_handed_back_to_him_as_work() {
        let night = Overnight {
            hours_away: 8,
            slots_posted: 4,
            slots_failed: 2,
            slots_recovered: 2,
            ..Default::default()
        };
        // She fixed them, so they are not the recommendation.
        assert!(
            night
                .recommendation()
                .is_none_or(|r| !r.contains("slots that failed"))
        );
    }
}

/// Reading what actually happened, from the files that recorded it.
///
/// # Why this lives here and not in the desktop crate
///
/// The struct above was written, tested, and then never called, because
/// assembling one meant reaching four different places and no single place
/// owned that job. Putting the gathering next to the shape is what closes the
/// gap between "trained to deliver a brief" and "a brief exists".
///
/// Every field is filled from a file on disk or left absent. Nothing here
/// estimates, and nothing here reports zero for something it could not read —
/// an unreadable journal produces no channel facts at all, rather than a night
/// that looks quiet because the reader broke.
pub mod assemble {
    use super::Overnight;
    use std::path::{Path, PathBuf};

    /// Where the autonomy worker records every publication attempt.
    fn publication_journal() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from)?;
        Some(
            home.join("Library/Application Support/com.eevee.desktop")
                .join("rankforge-autonomy/publication-journal.json"),
        )
    }

    /// Channel facts for the window he was away.
    ///
    /// Returns `(posted, failed, recovered)`. A slot counts as recovered when a
    /// later attempt for the SAME slot posted — which is the whole point of the
    /// retry ladder, and the difference between handing him three failures and
    /// telling him three failures were already dealt with.
    fn channel_night(journal: &Path, since_unix_ms: i64) -> Option<(u32, u32, u32)> {
        let raw = std::fs::read_to_string(journal).ok()?;
        let parsed: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let attempts = parsed.get("attempts")?.as_object()?;

        let mut posted_slots: Vec<String> = Vec::new();
        let mut failed_slots: Vec<String> = Vec::new();

        for attempt in attempts.values() {
            let recorded = attempt
                .get("updated_at")
                .or_else(|| attempt.get("created_at"))
                .and_then(|value| value.as_str())
                .and_then(unix_ms_of_rfc3339);
            if recorded.is_none_or(|at| at < since_unix_ms) {
                continue;
            }
            let slot = attempt
                .get("slot_id")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            match attempt.get("status").and_then(|value| value.as_str()) {
                Some("posted") => posted_slots.push(slot),
                // Anything that is neither posted nor still in flight is a
                // failure. Naming the successful states rather than the failing
                // ones means a new failure state is counted the day it appears,
                // instead of being silently invisible until someone notices.
                Some("pending") | Some("in_flight") | None => {}
                Some(_) => failed_slots.push(slot),
            }
        }

        let recovered = failed_slots
            .iter()
            .filter(|slot| !slot.is_empty() && posted_slots.contains(slot))
            .count() as u32;
        Some((
            posted_slots.len() as u32,
            failed_slots.len() as u32,
            recovered,
        ))
    }

    /// Milliseconds for an RFC 3339 timestamp, without pulling in a date crate.
    ///
    /// The journal writes UTC ISO-8601 with microseconds. Parsing just enough
    /// of it here keeps this module dependency-free; anything it cannot read
    /// returns `None` and the attempt is skipped rather than counted wrongly.
    fn unix_ms_of_rfc3339(stamp: &str) -> Option<i64> {
        let (date, rest) = stamp.split_once('T')?;
        let mut date_parts = date.split('-');
        let year: i64 = date_parts.next()?.parse().ok()?;
        let month: i64 = date_parts.next()?.parse().ok()?;
        let day: i64 = date_parts.next()?.parse().ok()?;

        let clock = rest
            .split(['+', 'Z', '-'])
            .next()
            .unwrap_or_default()
            .split('.')
            .next()
            .unwrap_or_default();
        let mut clock_parts = clock.split(':');
        let hour: i64 = clock_parts.next()?.parse().ok()?;
        let minute: i64 = clock_parts.next()?.parse().ok()?;
        let second: i64 = clock_parts.next().unwrap_or("0").parse().ok()?;

        // Days since the epoch, by the civil-date algorithm — exact for every
        // date this will ever see and shorter than taking on a dependency.
        let year = if month <= 2 { year - 1 } else { year };
        let era = if year >= 0 { year } else { year - 399 } / 400;
        let year_of_era = year - era * 400;
        let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        let days = era * 146_097 + day_of_era - 719_468;

        Some(((days * 86_400) + hour * 3_600 + minute * 60 + second) * 1_000)
    }

    /// How many things are still open on his priorities list.
    ///
    /// Unchecked task lines, which is how the file is actually written. A file
    /// that cannot be read contributes nothing rather than zero.
    fn open_on_the_queue() -> Option<u32> {
        let priorities = crate::vault::folder()?.join("Active Priorities.md");
        let raw = std::fs::read_to_string(priorities).ok()?;
        Some(
            raw.lines()
                .filter(|line| {
                    let trimmed = line.trim_start();
                    trimmed.starts_with("- [ ]") || trimmed.starts_with("* [ ]")
                })
                .count() as u32,
        )
    }

    /// What she has no source for, and must never report as zero.
    ///
    /// His example brief is full of revenue and downloads. Naming them as gaps
    /// is what lets her make a joke of it — "your app is still working on
    /// putting itself together" — instead of printing `$0` and being wrong in a
    /// way he would believe.
    fn unwired_sources() -> Vec<String> {
        let mut gaps = Vec::new();
        // Revenue arrives through the Meridian MCP; without it she is guessing.
        if std::env::var_os("EEVEE_REVENUE_SOURCE").is_none() {
            gaps.push("revenue".to_string());
        }
        if std::env::var_os("EEVEE_DOWNLOADS_SOURCE").is_none() {
            gaps.push("downloads".to_string());
        }
        gaps
    }

    /// Everything that happened while he was gone.
    ///
    /// Machine notices arrive as an argument rather than being gathered here:
    /// [`crate::machine_watch::notice`] is a DIFF against the previous
    /// snapshot, and the desktop watcher is the thing that holds it. Taking a
    /// second snapshot here would compare the machine against itself and report
    /// a clean night no matter what the watcher had actually seen.
    pub fn overnight(away_ms: i64, now_unix_ms: i64, machine_notices: Vec<String>) -> Overnight {
        let mut night = Overnight {
            hours_away: (away_ms / 3_600_000).max(0) as u32,
            cannot_see: unwired_sources(),
            machine_notices,
            ..Default::default()
        };
        let since = now_unix_ms.saturating_sub(away_ms.max(0));

        if let Some((posted, failed, recovered)) =
            publication_journal().and_then(|path| channel_night(&path, since))
        {
            night.slots_posted = posted;
            night.slots_failed = failed;
            night.slots_recovered = recovered;
        }
        if let Some(open) = open_on_the_queue() {
            night.open_items = open;
        }
        night
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_epoch_parses_to_zero() {
            assert_eq!(unix_ms_of_rfc3339("1970-01-01T00:00:00+00:00"), Some(0));
        }

        #[test]
        fn a_real_journal_timestamp_lands_where_it_should() {
            // The exact stamp shape the worker writes, microseconds and all.
            let at = unix_ms_of_rfc3339("2026-08-10T06:23:45.480876+00:00").unwrap();
            assert_eq!(at, 1_786_343_025_000, "2026-08-10 06:23:45 UTC");
        }

        #[test]
        fn a_retried_slot_is_recovered_rather_than_handed_back() {
            // The whole point of the retry ladder: he is told it was dealt
            // with, not handed the same failure as work.
            let journal = serde_json::json!({"attempts": {
                "a": {"slot_id": "2026-08-10#1", "status": "failed",
                      "updated_at": "2026-08-10T02:00:00+00:00"},
                "b": {"slot_id": "2026-08-10#1", "status": "posted",
                      "updated_at": "2026-08-10T02:40:00+00:00"},
            }});
            let file = std::env::temp_dir().join("eevee-brief-recovered.json");
            std::fs::write(&file, journal.to_string()).unwrap();
            let (posted, failed, recovered) = channel_night(&file, 0).unwrap();
            assert_eq!((posted, failed, recovered), (1, 1, 1));
        }

        #[test]
        fn last_nights_brief_does_not_include_last_weeks_posts() {
            let journal = serde_json::json!({"attempts": {
                "old": {"slot_id": "2026-08-01#1", "status": "posted",
                        "updated_at": "2026-08-01T02:00:00+00:00"},
                "new": {"slot_id": "2026-08-10#1", "status": "posted",
                        "updated_at": "2026-08-10T02:00:00+00:00"},
            }});
            let file = std::env::temp_dir().join("eevee-brief-window.json");
            std::fs::write(&file, journal.to_string()).unwrap();
            let since = unix_ms_of_rfc3339("2026-08-09T00:00:00+00:00").unwrap();
            assert_eq!(channel_night(&file, since).unwrap().0, 1);
        }

        #[test]
        fn an_unreadable_journal_is_absent_rather_than_a_quiet_night() {
            // The failure that would make her say "nothing happened" on a night
            // eight videos went out.
            assert!(channel_night(Path::new("/nonexistent/journal.json"), 0).is_none());
        }

        #[test]
        fn a_slot_still_in_flight_is_neither_posted_nor_failed() {
            let journal = serde_json::json!({"attempts": {
                "a": {"slot_id": "2026-08-10#3", "status": "pending",
                      "updated_at": "2026-08-10T05:00:00+00:00"},
            }});
            let file = std::env::temp_dir().join("eevee-brief-inflight.json");
            std::fs::write(&file, journal.to_string()).unwrap();
            assert_eq!(channel_night(&file, 0).unwrap(), (0, 0, 0));
        }

        #[test]
        fn revenue_is_named_as_a_gap_when_nothing_is_wired_to_it() {
            let night = overnight(9 * 3_600_000, 1_786_343_025_000, Vec::new());
            assert!(
                night.cannot_see.iter().any(|gap| gap == "revenue"),
                "{night:?}"
            );
            assert!(!night.facts().iter().any(|(_, value)| value == "0"));
        }
    }
}
