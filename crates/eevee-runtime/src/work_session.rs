//! Noticing that he has settled into something, and offering once.
//!
//! # Why this exists
//!
//! Owner instruction, 2026-08-10: "If she sees me in a claude code or codex
//! session, she should understand 'Oh he's working on this right now, let me
//! ask him stuff that may help'. It should be unprompted like I keep saying."
//!
//! She could already answer "what is he doing" — `machine.current_activity`
//! has existed the whole time. What she could not do is *notice on her own*,
//! because the initiative gate only accepts an [`Observation`] and nothing
//! produced one from his activity. So the capability was real and never once
//! fired.
//!
//! # The failure mode is being annoying, not being wrong
//!
//! This is the piece most likely to make her worse rather than better. An
//! assistant that pipes up every time he opens an editor is one he mutes in a
//! day, and a muted assistant is worth less than a silent one — he stops
//! reading the line that mattered.
//!
//! So three rules, and they are all about restraint:
//!
//! 1. **Settled, not started.** Twenty minutes in the same app, not two. He
//!    tab-hops constantly; the signal is that he stayed.
//! 2. **Once per session.** One offer, then silence until he moves to
//!    something genuinely different. Not once per tick, not a reminder.
//! 3. **Only where she can actually help.** A coding session on a repo she
//!    knows is worth an offer. Him reading the news is not, and neither is an
//!    app she has nothing to contribute to.
//!
//! And the offer has to be SPECIFIC. "Can I help?" is noise. "Want me to run
//! the route-loader tests while you're in there?" is a colleague, because it
//! proves she knows what he is actually doing.

use std::time::Duration;

/// How long he has to stay before it counts as settling into something.
///
/// Twenty minutes rather than five: he moves between windows constantly, and
/// an offer during the first minute of a session interrupts exactly the moment
/// he is loading the problem into his head.
pub const SETTLED_AFTER: Duration = Duration::from_secs(20 * 60);

/// A kind of work she can say something useful about.
///
/// Deliberately a closed set. An open one would have her offering to help with
/// a video call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkKind {
    /// An agent session — Claude Code, Codex, a terminal running one.
    PairedWithAnAgent,
    /// An editor or IDE on a repo she knows.
    Editing,
    /// A terminal, which could be anything, so she offers less.
    Terminal,
}

/// He has settled into something she can help with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettledInto {
    pub kind: WorkKind,
    pub application: String,
    /// The repository she believes he is in, when that is knowable.
    pub project: Option<String>,
    pub minutes: u32,
}

impl SettledInto {
    /// The observation, in plain words, for her to phrase herself.
    ///
    /// States what was seen and what she could offer — never a finished
    /// sentence, because a canned offer repeated across sessions is the exact
    /// thing that gets her muted.
    pub fn observed(&self) -> String {
        let where_at = match &self.project {
            Some(project) => format!("{} on {project}", self.application),
            None => self.application.clone(),
        };
        match self.kind {
            WorkKind::PairedWithAnAgent => format!(
                "He has been in {where_at} for {} minutes, working with an agent. \
                 Offer ONE specific thing that would help with what is actually \
                 open — tests, the failing case, the diff, the compliance list — \
                 then leave him alone.",
                self.minutes
            ),
            WorkKind::Editing => format!(
                "He has been editing in {where_at} for {} minutes. Offer one \
                 specific useful thing, or say nothing if there is nothing \
                 specific.",
                self.minutes
            ),
            WorkKind::Terminal => format!(
                "He has been in {where_at} for {} minutes. A terminal could be \
                 anything, so only speak if something concrete is already known \
                 to be waiting on him.",
                self.minutes
            ),
        }
    }
}

/// What kind of work this application represents, if any.
///
/// Matching on names rather than bundle ids because the agent sessions run
/// inside terminals and their bundle id says nothing useful.
pub fn classify(application: &str, window_title: Option<&str>) -> Option<WorkKind> {
    let name = application.to_ascii_lowercase();
    let title = window_title.unwrap_or_default().to_ascii_lowercase();

    // An agent session is the highest-value case and the hardest to see: it is
    // a terminal whose TITLE names the tool.
    if title.contains("claude") || title.contains("codex") || name.contains("claude") {
        return Some(WorkKind::PairedWithAnAgent);
    }
    if [
        "code", "cursor", "xcode", "zed", "sublime", "intellij", "webstorm", "pycharm",
    ]
    .iter()
    .any(|editor| name.contains(editor))
    {
        return Some(WorkKind::Editing);
    }
    if ["terminal", "iterm", "warp", "ghostty", "alacritty", "kitty"]
        .iter()
        .any(|shell| name.contains(shell))
    {
        return Some(WorkKind::Terminal);
    }
    None
}

/// What she last offered about, so she does not offer twice.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionMemory {
    pub offered_for: Option<String>,
}

impl SessionMemory {
    fn key(kind: WorkKind, application: &str, project: Option<&str>) -> String {
        format!("{kind:?}:{application}:{}", project.unwrap_or("-"))
    }
}

/// Should she say something, and about what?
///
/// Returns `None` far more often than `Some`, which is the intended ratio.
pub fn settled(
    application: &str,
    window_title: Option<&str>,
    project: Option<&str>,
    focused_for: Duration,
    at_the_keyboard: bool,
    memory: &mut SessionMemory,
) -> Option<SettledInto> {
    // Away from the keyboard is not working. Offering into an empty chair puts
    // a line above whatever he comes back to.
    if !at_the_keyboard {
        return None;
    }
    if focused_for < SETTLED_AFTER {
        return None;
    }
    let kind = classify(application, window_title)?;

    let key = SessionMemory::key(kind, application, project);
    if memory.offered_for.as_deref() == Some(key.as_str()) {
        return None;
    }
    memory.offered_for = Some(key);

    Some(SettledInto {
        kind,
        application: application.to_string(),
        project: project.map(str::to_string),
        minutes: (focused_for.as_secs() / 60) as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled_in(app: &str, title: Option<&str>, minutes: u64) -> Option<SettledInto> {
        settled(
            app,
            title,
            Some("Meridian"),
            Duration::from_secs(minutes * 60),
            true,
            &mut SessionMemory::default(),
        )
    }

    #[test]
    fn an_agent_session_is_what_she_is_looking_for() {
        // His exact case: a terminal whose title names the tool.
        let found = settled_in("Terminal", Some("claude — Meridian"), 25).unwrap();
        assert_eq!(found.kind, WorkKind::PairedWithAnAgent);
        assert!(
            found.observed().contains("Meridian"),
            "{}",
            found.observed()
        );
    }

    #[test]
    fn codex_counts_too() {
        let found = settled_in("iTerm2", Some("codex — ~/Meridian"), 30).unwrap();
        assert_eq!(found.kind, WorkKind::PairedWithAnAgent);
    }

    #[test]
    fn two_minutes_in_is_not_settled() {
        // He tab-hops constantly. The signal is that he STAYED.
        assert!(settled_in("Terminal", Some("claude"), 2).is_none());
    }

    #[test]
    fn she_does_not_offer_into_an_empty_chair() {
        let offer = settled(
            "Terminal",
            Some("claude"),
            None,
            Duration::from_secs(40 * 60),
            false,
            &mut SessionMemory::default(),
        );
        assert!(offer.is_none(), "away from the keyboard is not working");
    }

    #[test]
    fn she_offers_once_and_then_shuts_up() {
        // The difference between a colleague and something he mutes.
        let mut memory = SessionMemory::default();
        let first = settled(
            "Terminal",
            Some("claude"),
            Some("Meridian"),
            Duration::from_secs(25 * 60),
            true,
            &mut memory,
        );
        assert!(first.is_some());
        let second = settled(
            "Terminal",
            Some("claude"),
            Some("Meridian"),
            Duration::from_secs(40 * 60),
            true,
            &mut memory,
        );
        assert!(second.is_none(), "one offer per session, not one per tick");
    }

    #[test]
    fn moving_to_different_work_earns_a_fresh_offer() {
        let mut memory = SessionMemory::default();
        settled(
            "Terminal",
            Some("claude"),
            Some("Meridian"),
            Duration::from_secs(25 * 60),
            true,
            &mut memory,
        );
        let elsewhere = settled(
            "Terminal",
            Some("claude"),
            Some("E.E.V.E.E"),
            Duration::from_secs(25 * 60),
            true,
            &mut memory,
        );
        assert!(
            elsewhere.is_some(),
            "a different project is a different session"
        );
    }

    #[test]
    fn reading_the_news_is_not_an_invitation() {
        assert!(classify("Safari", Some("BBC News")).is_none());
        assert!(classify("Messages", None).is_none());
        assert!(classify("Zoom", Some("Meeting")).is_none());
    }

    #[test]
    fn a_bare_terminal_earns_the_quietest_treatment() {
        let found = settled_in("iTerm2", Some("~/Meridian"), 25).unwrap();
        assert_eq!(found.kind, WorkKind::Terminal);
        assert!(
            found.observed().contains("only speak if"),
            "a terminal could be anything: {}",
            found.observed()
        );
    }

    #[test]
    fn the_offer_is_never_a_finished_sentence() {
        // A canned offer repeated across sessions is what gets her muted.
        let found = settled_in("Terminal", Some("claude"), 25).unwrap();
        let said = found.observed();
        assert!(
            said.contains("Offer"),
            "it instructs her, rather than speaking for her"
        );
        assert!(
            !said.contains("Want me to"),
            "that would be the canned line itself"
        );
    }
}
