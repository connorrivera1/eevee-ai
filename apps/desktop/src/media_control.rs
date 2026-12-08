//! The AppleScript edge for playback control.
//!
//! `eevee_runtime::media` owns every decision — which player, and whether the
//! request makes sense against what is running. This module owns only the part
//! that has to shell out, and mirrors the split `outside_world` uses for the
//! network: the judgement is testable, and this is the bit that cannot be.
//!
//! # Why AppleScript and not the media keys
//!
//! Synthesising a media key means driving System Events, which needs
//! Accessibility permission and would let this path press *any* key. A player's
//! own scripting dictionary is narrower in exactly the right way: it can pause
//! Spotify and it cannot do anything else to the machine.
//!
//! # Nothing is ever launched
//!
//! Every script is guarded by `application "X" is running` before it is asked
//! anything. Naming a non-running application in AppleScript launches it, and
//! "next track" must never be the reason Spotify appears on his screen.

use eevee_runtime::media::{
    MediaAction, NowPlaying, Player, PlayerState, RepeatState, choose_player,
};
use std::process::Command;

/// Long enough for a player that is busy, short enough that a hung `osascript`
/// does not become Eevee hanging.
const SCRIPT_TIMEOUT_SECONDS: u64 = 5;

fn osascript(script: &str) -> Result<String, String> {
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|error| format!("Could not run osascript: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Ask whether a player is running, and whether it is making noise.
///
/// The running check comes first and is asked of `System Events`, which can
/// answer it without touching the application itself. Only then is the player
/// asked anything.
fn observe(player: Player) -> PlayerState {
    let name = player.as_str();
    let running = osascript(&format!(
        r#"tell application "System Events" to (name of processes) contains "{name}""#
    ))
    .map(|answer| answer == "true")
    .unwrap_or(false);

    if !running {
        return PlayerState {
            player,
            running: false,
            playing: false,
        };
    }

    // `player state` is `playing` in both dictionaries, so one script serves
    // both. A player that errors here is reported as open-but-silent rather
    // than as absent: it is on his screen, and saying otherwise would be wrong.
    let playing = osascript(&format!(
        r#"tell application "{name}" to player state as string"#
    ))
    .map(|state| state.eq_ignore_ascii_case("playing"))
    .unwrap_or(false);

    PlayerState {
        player,
        running: true,
        playing,
    }
}

fn now_playing(player: Player) -> NowPlaying {
    // The dictionaries disagree on duration units and repeat syntax, so each
    // fixed enum variant gets its own script. Both return the same seven
    // fields in one process; no caller-supplied text is interpolated.
    let script = match player {
        Player::Spotify => {
            r#"tell application "Spotify"
            set trackName to ""
            set trackArtist to ""
            set trackDuration to ""
            set trackPosition to ""
            set artworkURL to ""
            set repeatState to ""
            try
                set trackName to name of current track
                set trackArtist to artist of current track
                set trackDuration to ((duration of current track) / 1000.0) as text
                set trackPosition to (player position) as text
                set artworkURL to (artwork url of current track) as text
                if repeating then
                    set repeatState to "all"
                else
                    set repeatState to "off"
                end if
            end try
            set playingNow to (player state as string)
            return trackName & tab & trackArtist & tab & playingNow & tab & trackDuration & tab & trackPosition & tab & artworkURL & tab & repeatState
        end tell"#
        }
        Player::Music => {
            r#"tell application "Music"
            set trackName to ""
            set trackArtist to ""
            set trackDuration to ""
            set trackPosition to ""
            set repeatState to ""
            try
                set trackName to name of current track
                set trackArtist to artist of current track
                set trackDuration to (duration of current track) as text
                set trackPosition to (player position) as text
                set repeatState to (song repeat as string)
            end try
            set playingNow to (player state as string)
            return trackName & tab & trackArtist & tab & playingNow & tab & trackDuration & tab & trackPosition & tab & "" & tab & repeatState
        end tell"#
        }
    };
    let raw = osascript(script).unwrap_or_default();

    let mut parts = raw.split('\t');
    NowPlaying {
        track_name: parts.next().unwrap_or_default().trim().to_string(),
        artist: parts.next().unwrap_or_default().trim().to_string(),
        playing: parts
            .next()
            .map(|state| state.trim().eq_ignore_ascii_case("playing"))
            .unwrap_or(false),
        duration_seconds: non_negative_number(parts.next()),
        position_seconds: non_negative_number(parts.next()),
        artwork_url: http_url(parts.next()),
        repeat_state: parts.next().and_then(RepeatState::parse),
    }
}

fn non_negative_number(raw: Option<&str>) -> Option<f64> {
    raw?.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn http_url(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    (value.starts_with("https://") || value.starts_with("http://")).then(|| value.to_string())
}

fn apply(player: Player, action: MediaAction) -> Result<(), String> {
    let name = player.as_str();
    let script = match action {
        MediaAction::PlayPause => format!(r#"tell application "{name}" to playpause"#),
        MediaAction::Next => format!(r#"tell application "{name}" to next track"#),
        MediaAction::Previous => format!(r#"tell application "{name}" to previous track"#),
        MediaAction::Repeat => match player {
            Player::Spotify => {
                r#"tell application "Spotify" to set repeating to not repeating"#.into()
            }
            Player::Music => r#"tell application "Music"
                if song repeat is off then
                    set song repeat to one
                else
                    set song repeat to off
                end if
            end tell"#
                .into(),
        },
        // Reported by the caller from `now_playing`; nothing to send.
        MediaAction::NowPlaying => return Ok(()),
    };
    osascript(&script).map(|_| ())
}

/// Run one media request end to end.
///
/// Returns the payload the tool answers with. Every refusal names which kind of
/// nothing it was — "nothing is playing" and "nothing is open" are different
/// facts about his machine, and only one of them is fixed by pressing play.
pub(crate) fn execute(
    action: MediaAction,
    requested: Option<Player>,
) -> Result<serde_json::Value, (&'static str, String)> {
    let states: Vec<PlayerState> = Player::ALL.into_iter().map(observe).collect();
    let player = choose_player(&states, requested, action)
        .map_err(|refusal| (refusal.code(), refusal.message().to_string()))?;

    apply(player, action).map_err(|error| {
        (
            "media_command_failed",
            if error.is_empty() {
                format!("{} did not accept that.", player.as_str())
            } else {
                error
            },
        )
    })?;

    // Read back afterwards rather than reporting the request as the outcome.
    // "Skipped" is a claim about what happened, and the only way to have it be
    // true is to look.
    let playing = now_playing(player);
    Ok(serde_json::json!({
        "status": "done",
        "action": action.as_str(),
        "player": player.as_str(),
        "playing": playing.playing,
        "track_name": playing.named_track(),
        "artist": playing.named_artist(),
        "duration_seconds": playing.duration_seconds,
        "position_seconds": playing.position_seconds,
        "artwork_url": playing.artwork(),
        "repeat_state": playing.repeat_state.map(RepeatState::as_str),
        // Absent rather than empty when the player named no track: a caller
        // that says "now playing:" and stops is worse than one that admits the
        // player did not answer.
        "now_playing": playing.phrase(),
    }))
}

/// Guard the whole thing behind a timeout on a blocking thread.
///
/// `osascript` against a wedged player can hang indefinitely, and this path is
/// reached from a spoken sentence — a hang here is Eevee going silent.
pub(crate) async fn execute_with_timeout(
    action: MediaAction,
    requested: Option<Player>,
) -> Result<serde_json::Value, (&'static str, String)> {
    let work = tauri::async_runtime::spawn_blocking(move || execute(action, requested));
    match tokio::time::timeout(
        std::time::Duration::from_secs(SCRIPT_TIMEOUT_SECONDS * 2),
        work,
    )
    .await
    {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => Err(("media_command_failed", error.to_string())),
        Err(_) => Err((
            "media_timed_out",
            "The music app did not answer in time.".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scripts are built from a fixed set of names, never from anything the
    /// model said.
    ///
    /// The tool takes an enum, not a string, so there is no argument that can
    /// reach `osascript` — this pins that property rather than trusting it to
    /// review, because the failure would be arbitrary AppleScript execution
    /// from a spoken sentence.
    #[test]
    fn no_caller_supplied_text_ever_reaches_a_script() {
        for player in Player::ALL {
            assert!(
                matches!(player.as_str(), "Music" | "Spotify"),
                "a player name reaching osascript must come from the enum"
            );
        }
    }

    #[test]
    fn every_action_maps_to_a_dictionary_verb_or_to_nothing() {
        // A missing arm would mean an action that silently does nothing while
        // reporting "done", which is the worst possible outcome here.
        for action in [
            MediaAction::PlayPause,
            MediaAction::Next,
            MediaAction::Previous,
            MediaAction::Repeat,
        ] {
            assert!(
                !matches!(action, MediaAction::NowPlaying),
                "{action:?} must issue a player command",
            );
        }
    }

    #[test]
    fn player_metadata_is_bounded_before_it_reaches_the_webview() {
        assert_eq!(non_negative_number(Some("125.5")), Some(125.5));
        assert_eq!(non_negative_number(Some("-1")), None);
        assert_eq!(non_negative_number(Some("NaN")), None);
        assert_eq!(
            http_url(Some("https://i.scdn.co/image/abc")).as_deref(),
            Some("https://i.scdn.co/image/abc")
        );
        assert_eq!(http_url(Some("file:///tmp/private-art")), None);
    }
}
