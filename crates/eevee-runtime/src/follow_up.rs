//! Things he asked for, and whether anyone ever came back to him.
//!
//! # Why this exists
//!
//! From his JARVIS list: she should remember dates and follow up unasked —
//! "you asked about X three days ago and I never came back to you."
//!
//! She was trained to say that and there has never been anywhere for the fact
//! to live. A thing he mentions on Tuesday exists only in that conversation,
//! and by Thursday the only record is a transcript nobody re-reads. So the
//! trained behaviour could never fire on a real open item, only on an invented
//! one — which is worse than silence.
//!
//! # What makes this different from a to-do list
//!
//! He has a priorities file and does not need a second one. This tracks a
//! narrower and more embarrassing thing: **promises with an age**. Something he
//! asked for, or she said she would do, that has since gone quiet.
//!
//! The value is entirely in the age. "There is an open item about the Shopify
//! listing" is a queue entry. "You asked about the Shopify listing four days
//! ago and I have said nothing since" is an admission, and it is the one that
//! actually gets it moving.
//!
//! # The failure mode is nagging
//!
//! An assistant that reminds him of the same thing every hour is one he learns
//! to ignore, and then the important reminder goes past unread too. So:
//!
//! 1. Nothing is raised before it has actually gone stale.
//! 2. Each item is raised a bounded number of times, at widening intervals.
//! 3. Any mention of it — his or hers — resets it. Talking about it IS the
//!    follow-up; saying "you never came back to me about X" ten minutes after
//!    discussing X is the single fastest way to look broken.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long something sits before it counts as having gone quiet.
///
/// A day rather than an hour: he works in long passes and half of what he says
/// in the morning is still live at dinner. Raising it the same afternoon is not
/// diligence, it is interrupting.
pub const GONE_QUIET_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// How many times one item may be raised before she leaves it alone.
///
/// Three, at widening gaps. Something he has declined to act on three times is
/// something he has decided about, whatever he said at the time, and a fourth
/// reminder is her arguing with him.
pub const MAX_REMINDERS: u32 = 3;

/// Something he asked for that has not been closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promise {
    /// What it was, in his words where possible.
    pub what: String,
    /// When it was first said.
    pub raised_at_unix_ms: i64,
    /// Last time either of them touched the subject.
    pub last_touched_unix_ms: i64,
    /// How many times she has brought it up unasked.
    pub reminders_sent: u32,
    /// Set when it is done, or when he says to drop it.
    pub closed: bool,
}

impl Promise {
    pub fn new(what: impl Into<String>, at_unix_ms: i64) -> Self {
        Self {
            what: what.into(),
            raised_at_unix_ms: at_unix_ms,
            last_touched_unix_ms: at_unix_ms,
            reminders_sent: 0,
            closed: false,
        }
    }

    /// How long since anyone said anything about it.
    pub fn quiet_for(&self, now_unix_ms: i64) -> Duration {
        Duration::from_millis(now_unix_ms.saturating_sub(self.last_touched_unix_ms).max(0) as u64)
    }

    /// Whole days since he first raised it — the number that does the work.
    pub fn days_old(&self, now_unix_ms: i64) -> i64 {
        now_unix_ms.saturating_sub(self.raised_at_unix_ms) / 86_400_000
    }

    /// Is it time to say something about this one?
    ///
    /// The interval widens with each reminder: a day, then three, then a week.
    /// Something raised twice and still untouched is not urgent, and treating
    /// it as urgent is how she becomes background noise.
    pub fn worth_raising(&self, now_unix_ms: i64) -> bool {
        if self.closed || self.reminders_sent >= MAX_REMINDERS {
            return false;
        }
        let wait = GONE_QUIET_AFTER * (1 + self.reminders_sent * 2);
        self.quiet_for(now_unix_ms) >= wait
    }

    /// The observation, as facts rather than a sentence.
    ///
    /// The same rule as the morning brief: a sentence built here is a sentence
    /// said identically every time, and this one would be said about every
    /// open item he has. She writes the words.
    pub fn observed(&self, now_unix_ms: i64) -> String {
        format!(
            "he asked about this {} days ago and nothing has been said since: {}. \
             Say so plainly, offer to pick it up, and drop it if he is not interested.",
            self.days_old(now_unix_ms).max(0),
            self.what
        )
    }
}

/// Every open promise, and the file it lives in.
///
/// A flat list rather than a database: it will hold tens of items, it has to be
/// readable by him in a text editor, and it lives in her vault folder where she
/// is already allowed to write.
#[derive(Clone, Debug, Default)]
pub struct FollowUps {
    pub promises: Vec<Promise>,
}

impl FollowUps {
    /// Record something he asked for.
    ///
    /// Touching an existing entry rather than adding a second one: he says the
    /// same thing more than once, and two entries would mean two reminders
    /// about one subject, which reads as her having lost track.
    pub fn note(&mut self, what: &str, at_unix_ms: i64) {
        if let Some(existing) = self
            .promises
            .iter_mut()
            .find(|promise| same_subject(&promise.what, what))
        {
            existing.last_touched_unix_ms = at_unix_ms;
            existing.closed = false;
            return;
        }
        self.promises.push(Promise::new(what, at_unix_ms));
    }

    /// Either of them mentioned it — the clock resets.
    ///
    /// Talking about it IS the follow-up. Saying "you never came back to me
    /// about the Shopify listing" ten minutes after discussing the Shopify
    /// listing is the fastest possible way to look broken.
    pub fn touched(&mut self, subject: &str, at_unix_ms: i64) {
        for promise in self
            .promises
            .iter_mut()
            .filter(|promise| same_subject(&promise.what, subject))
        {
            promise.last_touched_unix_ms = at_unix_ms;
            promise.reminders_sent = 0;
        }
    }

    /// Done, or he said to drop it.
    pub fn close(&mut self, subject: &str) {
        for promise in self
            .promises
            .iter_mut()
            .filter(|promise| same_subject(&promise.what, subject))
        {
            promise.closed = true;
        }
    }

    /// The single item most worth raising, if any.
    ///
    /// One, not all of them. A list of five things he has let slide is a
    /// telling-off; the oldest one is a colleague noticing.
    pub fn most_overdue(&self, now_unix_ms: i64) -> Option<&Promise> {
        self.promises
            .iter()
            .filter(|promise| promise.worth_raising(now_unix_ms))
            .max_by_key(|promise| promise.quiet_for(now_unix_ms))
    }

    /// Mark that she has now raised it.
    pub fn raised(&mut self, subject: &str, at_unix_ms: i64) {
        for promise in self
            .promises
            .iter_mut()
            .filter(|promise| same_subject(&promise.what, subject))
        {
            promise.reminders_sent += 1;
            promise.last_touched_unix_ms = at_unix_ms;
        }
    }

    /// Where the record lives, inside her own vault folder.
    pub fn path() -> Option<PathBuf> {
        Some(crate::vault::folder()?.join("Open Loops.md"))
    }

    /// Read the record, tolerating a missing or partly-broken file.
    ///
    /// A malformed line is skipped rather than failing the load: losing one
    /// entry is a missed reminder, and refusing to load is every reminder.
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut found = Vec::new();
        for line in raw.lines() {
            let line = line.trim();
            let Some(body) = line.strip_prefix("- ") else {
                continue;
            };
            // `<what> | raised=<ms> | touched=<ms> | reminders=<n> | closed=<bool>`
            let mut fields = body.split(" | ");
            let Some(what) = fields.next() else { continue };
            let mut promise = Promise::new(what.trim(), 0);
            for field in fields {
                let Some((key, value)) = field.split_once('=') else {
                    continue;
                };
                match key.trim() {
                    "raised" => promise.raised_at_unix_ms = value.trim().parse().unwrap_or(0),
                    "touched" => promise.last_touched_unix_ms = value.trim().parse().unwrap_or(0),
                    "reminders" => promise.reminders_sent = value.trim().parse().unwrap_or(0),
                    "closed" => promise.closed = value.trim() == "true",
                    _ => {}
                }
            }
            if promise.last_touched_unix_ms == 0 {
                promise.last_touched_unix_ms = promise.raised_at_unix_ms;
            }
            if !promise.what.is_empty() {
                found.push(promise);
            }
        }
        Self { promises: found }
    }

    /// Write it back, in a shape he can read and edit himself.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let mut text = String::from(
            "# Open Loops\n\n\
             Things asked for that nobody has come back to. Eevee maintains this; \
             edit or delete lines freely — a line you remove stops being chased.\n\n",
        );
        for promise in &self.promises {
            text.push_str(&format!(
                "- {} | raised={} | touched={} | reminders={} | closed={}\n",
                promise.what,
                promise.raised_at_unix_ms,
                promise.last_touched_unix_ms,
                promise.reminders_sent,
                promise.closed,
            ));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    }
}

/// Are these two the same subject?
///
/// Deliberately crude — significant word overlap, not semantics. A model could
/// do better and would need a call to do it, and this runs on a timer where a
/// wrong merge costs one missed reminder and a wrong split costs one duplicate.
/// Neither is worth a round trip.
fn same_subject(left: &str, right: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.to_ascii_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| word.len() > 3)
            .map(str::to_string)
            .collect()
    };
    let left_words = words(left);
    let right_words = words(right);
    if left_words.is_empty() || right_words.is_empty() {
        return false;
    }
    let shared = left_words
        .iter()
        .filter(|word| right_words.contains(word))
        .count();
    shared * 2 >= left_words.len().min(right_words.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn something_said_this_morning_is_not_chased_this_afternoon() {
        // He works in long passes. Half of what he says at 09:00 is still live
        // at 18:00, and chasing it is interrupting, not diligence.
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        assert!(loops.most_overdue(6 * 3_600_000).is_none());
    }

    #[test]
    fn something_left_for_days_is_raised_with_its_age() {
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        let found = loops.most_overdue(4 * DAY).expect("four days is quiet");
        assert_eq!(found.days_old(4 * DAY), 4);
        assert!(found.observed(4 * DAY).contains("4 days ago"));
    }

    #[test]
    fn talking_about_it_is_the_follow_up() {
        // "You never came back to me about X" ten minutes after discussing X is
        // the fastest way to look broken.
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        loops.touched("shopify listing", 4 * DAY);
        assert!(loops.most_overdue(4 * DAY + 3_600_000).is_none());
    }

    #[test]
    fn she_stops_after_three_and_does_not_argue_with_him() {
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        let mut now = 0;
        for _ in 0..MAX_REMINDERS {
            now += 30 * DAY;
            assert!(loops.most_overdue(now).is_some(), "reminder at {now}");
            loops.raised("shopify", now);
        }
        assert!(
            loops.most_overdue(now + 90 * DAY).is_none(),
            "three refusals is a decision, whatever he said at the time"
        );
    }

    #[test]
    fn the_gap_widens_rather_than_repeating_daily() {
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        loops.raised("shopify", 2 * DAY);
        // One day of quiet was enough the first time; it is not enough now.
        assert!(loops.most_overdue(3 * DAY).is_none());
        assert!(loops.most_overdue(6 * DAY).is_some());
    }

    #[test]
    fn saying_it_twice_does_not_make_two_reminders() {
        let mut loops = FollowUps::default();
        loops.note("look at the Shopify compliance listing", 0);
        loops.note("the Shopify compliance listing again", 3_600_000);
        assert_eq!(loops.promises.len(), 1, "{:?}", loops.promises);
    }

    #[test]
    fn only_the_oldest_is_raised_rather_than_a_telling_off() {
        // A list of five things he let slide is an accusation. The oldest one
        // is a colleague noticing.
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        loops.note("the RevenueCat keys", DAY);
        loops.note("the podcast intro", 2 * DAY);
        let found = loops.most_overdue(10 * DAY).unwrap();
        assert!(found.what.contains("Shopify"));
    }

    #[test]
    fn closing_it_ends_the_chasing() {
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 0);
        loops.close("shopify listing");
        assert!(loops.most_overdue(30 * DAY).is_none());
    }

    #[test]
    fn the_record_survives_a_restart() {
        let mut loops = FollowUps::default();
        loops.note("the Shopify compliance listing", 1000);
        loops.raised("shopify", 5000);
        let file = std::env::temp_dir().join("eevee-open-loops-roundtrip.md");
        loops.save_to(&file).unwrap();
        let read_back = FollowUps::load_from(&file);
        assert_eq!(read_back.promises, loops.promises);
    }

    #[test]
    fn a_broken_line_costs_one_entry_and_not_every_entry() {
        let file = std::env::temp_dir().join("eevee-open-loops-broken.md");
        std::fs::write(
            &file,
            "# Open Loops\n\n- \n- the Shopify listing | raised=0 | touched=0\ngarbage\n",
        )
        .unwrap();
        let loops = FollowUps::load_from(&file);
        assert_eq!(loops.promises.len(), 1, "{:?}", loops.promises);
    }

    #[test]
    fn a_missing_file_is_an_empty_list_rather_than_a_failure() {
        let loops = FollowUps::load_from(Path::new("/nonexistent/Open Loops.md"));
        assert!(loops.promises.is_empty());
    }
}
