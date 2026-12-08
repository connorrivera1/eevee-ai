//! Which player to talk to, and what to say about it afterwards.
//!
//! # Why the decision is separate from the AppleScript
//!
//! Controlling playback on a Mac is two problems wearing one coat. The second
//! is mechanical — `tell application "Spotify" to playpause` — and is not
//! interesting. The first is: *which* player did he mean, when Music and
//! Spotify are both installed, either might be running, and only one of them
//! is actually making noise.
//!
//! Getting that wrong is not a small error. "Pause" that pauses the silent
//! player and leaves the music going reads as the assistant simply not
//! working, and he has to go and do it himself — which is the whole complaint
//! this is meant to answer.
//!
//! So the choice lives here, as a function over what was observed, and the
//! module holds no `Command` and no side effect at all.
//!
//! # Nothing is ever launched
//!
//! A player that is not running is not a candidate. "Next track" must never be
//! the reason Spotify appears on his screen — he asked to skip a song, and an
//! application launching is not that.

use serde::{Deserialize, Serialize};

/// A player Eevee knows how to drive.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Player {
    Music,
    Spotify,
}

impl Player {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Music => "Music",
            Self::Spotify => "Spotify",
        }
    }

    /// Every player, in the order ties are broken.
    ///
    /// Music first because it is the one that ships with the machine, so on a
    /// Mac where both are merely open and neither is playing it is the less
    /// surprising guess.
    pub const ALL: [Self; 2] = [Self::Music, Self::Spotify];
}

/// What a player looked like when it was asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlayerState {
    pub player: Player,
    pub running: bool,
    /// Playing right now, as opposed to open-and-paused.
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum MediaAction {
    PlayPause,
    Next,
    Previous,
    Repeat,
    NowPlaying,
}

impl MediaAction {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "play_pause" | "play" | "pause" | "toggle" => Some(Self::PlayPause),
            "next" | "skip" => Some(Self::Next),
            "previous" | "back" => Some(Self::Previous),
            "repeat" | "loop" => Some(Self::Repeat),
            "now_playing" | "status" => Some(Self::NowPlaying),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlayPause => "play_pause",
            Self::Next => "next",
            Self::Previous => "previous",
            Self::Repeat => "repeat",
            Self::NowPlaying => "now_playing",
        }
    }

    /// True when the action changes what he hears.
    ///
    /// `NowPlaying` does not, which is why it is allowed to answer from a
    /// paused player while the others are not.
    pub const fn changes_playback(self) -> bool {
        matches!(self, Self::PlayPause | Self::Next | Self::Previous)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaRefusal {
    /// Nothing is running, so there is nothing to control.
    NothingRunning,
    /// Something is open but nothing is playing, and he asked to skip.
    ///
    /// Distinct from `NothingRunning` on purpose: "nothing's playing" and
    /// "Spotify isn't open" are different facts about his machine, and
    /// collapsing them would make one of the two answers wrong.
    NothingPlaying,
}

impl MediaRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::NothingRunning => "no_player_running",
            Self::NothingPlaying => "nothing_is_playing",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::NothingRunning => "Nothing is open to control — Music and Spotify are both shut.",
            Self::NothingPlaying => "Nothing is playing right now.",
        }
    }
}

/// Pick the player an action should be sent to.
///
/// The rules, in order:
///
/// 1. A player he named wins, if it is running — he was explicit.
/// 2. Otherwise the one that is actually playing. This is the case that
///    matters: with Music open-and-paused and Spotify playing, "pause" has
///    exactly one correct target and it is not the first one in the list.
/// 3. Otherwise, for an action that only reports, any running player.
/// 4. Otherwise refuse, and say which kind of nothing it was.
pub fn choose_player(
    states: &[PlayerState],
    requested: Option<Player>,
    action: MediaAction,
) -> Result<Player, MediaRefusal> {
    let running: Vec<&PlayerState> = states.iter().filter(|state| state.running).collect();
    if running.is_empty() {
        return Err(MediaRefusal::NothingRunning);
    }

    if let Some(wanted) = requested {
        // Named but shut is `NothingRunning`, not a silent fallback to the
        // other player. Skipping a track in Spotify because Music was closed
        // is not a smaller error than doing nothing; it is a stranger one.
        return running
            .iter()
            .find(|state| state.player == wanted)
            .map(|state| state.player)
            .ok_or(MediaRefusal::NothingRunning);
    }

    if let Some(sounding) = Player::ALL
        .iter()
        .find_map(|player| running.iter().find(|s| s.player == *player && s.playing))
    {
        return Ok(sounding.player);
    }

    if action.changes_playback() {
        // Open but silent, and he asked to skip. There is no track to skip.
        // Except for play/pause, which is exactly how he starts one.
        if action != MediaAction::PlayPause {
            return Err(MediaRefusal::NothingPlaying);
        }
    }

    Player::ALL
        .iter()
        .find_map(|player| running.iter().find(|s| s.player == *player))
        .map(|state| state.player)
        .ok_or(MediaRefusal::NothingRunning)
}

/// What is playing, as the player reported it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatState {
    Off,
    One,
    All,
}

impl RepeatState {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "false" => Some(Self::Off),
            "one" => Some(Self::One),
            "all" | "true" => Some(Self::All),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::One => "one",
            Self::All => "all",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NowPlaying {
    pub track_name: String,
    pub artist: String,
    pub duration_seconds: Option<f64>,
    pub position_seconds: Option<f64>,
    pub artwork_url: Option<String>,
    pub repeat_state: Option<RepeatState>,
    pub playing: bool,
}

impl NowPlaying {
    pub fn named_track(&self) -> Option<&str> {
        let track = self.track_name.trim();
        (!track.is_empty()).then_some(track)
    }

    pub fn named_artist(&self) -> Option<&str> {
        let artist = self.artist.trim();
        (!artist.is_empty()).then_some(artist)
    }

    pub fn artwork(&self) -> Option<&str> {
        self.artwork_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
    }

    /// One line to say back to him, or `None` when there is nothing to say.
    ///
    /// Returns `None` rather than a cheerful empty string when the player gave
    /// no track: an assistant that says "now playing:" and stops is worse than
    /// one that admits the player did not answer.
    pub fn phrase(&self) -> Option<String> {
        let track = self.named_track()?;
        Some(match self.named_artist() {
            Some(artist) => format!("{track} by {artist}"),
            None => track.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(player: Player, running: bool, playing: bool) -> PlayerState {
        PlayerState {
            player,
            running,
            playing,
        }
    }

    #[test]
    fn the_player_actually_making_noise_wins() {
        // The case that matters. Music is open and paused; Spotify is playing.
        // "Pause" has one correct target, and it is not the first in the list.
        let states = [
            state(Player::Music, true, false),
            state(Player::Spotify, true, true),
        ];
        assert_eq!(
            choose_player(&states, None, MediaAction::PlayPause),
            Ok(Player::Spotify)
        );
    }

    #[test]
    fn a_player_he_named_wins_even_if_the_other_is_playing() {
        let states = [
            state(Player::Music, true, false),
            state(Player::Spotify, true, true),
        ];
        assert_eq!(
            choose_player(&states, Some(Player::Music), MediaAction::PlayPause),
            Ok(Player::Music)
        );
    }

    #[test]
    fn naming_a_player_that_is_shut_refuses_rather_than_using_the_other() {
        // Skipping a track in Spotify because Music was closed is not a smaller
        // error than doing nothing — it is a stranger one.
        let states = [
            state(Player::Music, false, false),
            state(Player::Spotify, true, true),
        ];
        assert_eq!(
            choose_player(&states, Some(Player::Music), MediaAction::Next),
            Err(MediaRefusal::NothingRunning)
        );
    }

    #[test]
    fn nothing_open_and_nothing_playing_are_different_answers() {
        let shut = [
            state(Player::Music, false, false),
            state(Player::Spotify, false, false),
        ];
        assert_eq!(
            choose_player(&shut, None, MediaAction::Next),
            Err(MediaRefusal::NothingRunning)
        );

        let open_but_silent = [
            state(Player::Music, true, false),
            state(Player::Spotify, false, false),
        ];
        assert_eq!(
            choose_player(&open_but_silent, None, MediaAction::Next),
            Err(MediaRefusal::NothingPlaying)
        );
    }

    #[test]
    fn play_pause_can_start_a_silent_player_but_skip_cannot() {
        // Play/pause on an open, paused player is exactly how he starts music.
        // Skip on the same player has no track to skip.
        let states = [state(Player::Music, true, false)];
        assert_eq!(
            choose_player(&states, None, MediaAction::PlayPause),
            Ok(Player::Music)
        );
        assert_eq!(
            choose_player(&states, None, MediaAction::Next),
            Err(MediaRefusal::NothingPlaying)
        );
    }

    #[test]
    fn asking_what_is_playing_works_on_a_paused_player() {
        // It reports rather than changes, so a paused player is a fine source.
        let states = [state(Player::Spotify, true, false)];
        assert_eq!(
            choose_player(&states, None, MediaAction::NowPlaying),
            Ok(Player::Spotify)
        );
    }

    #[test]
    fn a_player_that_is_not_running_is_never_launched_into() {
        // Every path either returns a running player or refuses. "Next track"
        // must never be the reason an application appears on his screen.
        for action in [
            MediaAction::PlayPause,
            MediaAction::Next,
            MediaAction::Previous,
            MediaAction::Repeat,
            MediaAction::NowPlaying,
        ] {
            for requested in [None, Some(Player::Music), Some(Player::Spotify)] {
                let states = [
                    state(Player::Music, false, false),
                    state(Player::Spotify, false, false),
                ];
                assert!(
                    choose_player(&states, requested, action).is_err(),
                    "{action:?} with {requested:?} reached a player that was not running"
                );
            }
        }
    }

    #[test]
    fn the_words_he_would_actually_use_all_parse() {
        for (spoken, expected) in [
            ("pause", MediaAction::PlayPause),
            ("play", MediaAction::PlayPause),
            ("toggle", MediaAction::PlayPause),
            ("skip", MediaAction::Next),
            ("next", MediaAction::Next),
            ("back", MediaAction::Previous),
            ("repeat", MediaAction::Repeat),
            ("status", MediaAction::NowPlaying),
            ("  NEXT  ", MediaAction::Next),
        ] {
            assert_eq!(MediaAction::parse(spoken), Some(expected), "{spoken}");
        }
        assert_eq!(MediaAction::parse("eject"), None);
    }

    #[test]
    fn a_player_that_named_no_track_says_nothing_rather_than_half_a_sentence() {
        assert_eq!(NowPlaying::default().phrase(), None);
        assert_eq!(
            NowPlaying {
                track_name: "  ".into(),
                artist: "Someone".into(),
                playing: true,
                ..NowPlaying::default()
            }
            .phrase(),
            None
        );
    }

    #[test]
    fn a_track_with_no_artist_is_still_worth_saying() {
        assert_eq!(
            NowPlaying {
                track_name: "Untitled Demo".into(),
                artist: String::new(),
                playing: true,
                ..NowPlaying::default()
            }
            .phrase()
            .as_deref(),
            Some("Untitled Demo")
        );
        assert_eq!(
            NowPlaying {
                track_name: "Blue in Green".into(),
                artist: "Miles Davis".into(),
                playing: true,
                ..NowPlaying::default()
            }
            .phrase()
            .as_deref(),
            Some("Blue in Green by Miles Davis")
        );
    }

    #[test]
    fn repeat_state_accepts_each_players_fixed_readback() {
        assert_eq!(RepeatState::parse("off"), Some(RepeatState::Off));
        assert_eq!(RepeatState::parse("one"), Some(RepeatState::One));
        assert_eq!(RepeatState::parse("all"), Some(RepeatState::All));
        assert_eq!(RepeatState::parse("true"), Some(RepeatState::All));
        assert_eq!(RepeatState::parse("unknown"), None);
    }
}
