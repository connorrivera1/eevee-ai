//! The closed vocabulary of view changes the conversational model may ask for.
//!
//! # What this is
//!
//! Three actions — put a map up, put a chart up, open an article — that the
//! model can request *as a side effect of answering*, so "pull up a map of
//! where that happened" works mid-sentence instead of needing a separate
//! command. Everything flows through `parse` below: one validated path, not
//! three parallel ones, because three would be three places to get the
//! validation subtly different.
//!
//! # Why the arguments are references and not values
//!
//! This is a prompt-injection boundary, not a tidiness preference.
//!
//! Briefing content reaches the model tagged `trust: "untrusted_external"` —
//! it is fetched from the open web and flows into the very same context that
//! produces these actions. If the model could emit an arbitrary URL for
//! `open_article`, then text inside a headline could steer Eevee into
//! opening an attacker-chosen destination, and the only thing standing
//! between the two would be an instruction in a prompt asking the model not
//! to be fooled. That is not a control.
//!
//! So the model names a *reference* and the runtime resolves it against state
//! it fetched itself:
//!
//! * `open_article` takes a story id from the current rundown. The runtime
//!   holds the URL. An id that does not resolve is rejected, never guessed at.
//! * `show_chart` takes an instrument that must already be tracked. The set
//!   is closed and small.
//! * `show_map` is the one exception and takes a place string, because places
//!   genuinely come out of story prose and there is no id to name. That is
//!   acceptable only because the blast radius is bounded — the worst case is
//!   a map of somewhere irrelevant — and it is still sanitised for length and
//!   character set, and still fails closed when it does not geocode.
//!
//! # Why there is no approval prompt
//!
//! These are read-only, reversible view changes. Interposing "approve this?"
//! in front of a map appearing would destroy the exact fluency the feature
//! exists for, and would train the owner to dismiss approval dialogs
//! reflexively — which degrades that mechanism everywhere it genuinely
//! matters. The runtime still *validates*: an unknown action name is
//! rejected, arguments must resolve. Authorization is standing and automatic;
//! validation is not.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The instruments Eevee actually tracks. Closed by construction — the
/// ambient provider polls exactly these, so a chart request naming anything
/// else is asking for something that does not exist.
pub const TRACKED_INSTRUMENTS: [&str; 4] = ["sp500", "dow", "nasdaq", "btc_usd"];

/// Longest place string accepted. Long enough for "Nouvelle-Aquitaine,
/// France"; short enough that nothing interesting fits.
pub const MAX_PLACE_CHARS: usize = 120;

/// Longest coverage subject accepted.
///
/// Wider than a place because a subject is a headline-shaped phrase rather than
/// a name — "the wildfire evacuation orders in Los Angeles County" is a
/// reasonable thing for her to want coverage of. Still bounded: this becomes a
/// search query, and a query long enough to hide an instruction in is a query
/// long enough to be a bug.
pub const MAX_SUBJECT_CHARS: usize = 200;

/// The two camera compositions visible in the Reel references.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresentationCameraMode {
    /// Full-bleed desk feed, with the orb hidden until the return assembly.
    Desk,
    /// Full-bleed hand-tracking feed with the translated orb and ticker.
    Gesture,
}

/// The persistent first-class workspaces the runtime may raise.
///
/// This is deliberately closed. A model can select an installed workspace,
/// but it cannot smuggle an arbitrary route or component name into the UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceSurface {
    Projects,
    CodeDiff,
    Research,
    Meridian,
    Rankforge,
    Marketing,
    Health,
    Status,
}

/// A validated request for a view change.
///
/// `Eq` was dropped when [`Compose`](Self::Compose) arrived: a composed surface
/// can carry chart points and a progress fraction, and `f64` has no total
/// equality. `PartialEq` is what every use here actually wanted — these are
/// compared in assertions, never used as a map key.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PresentationAction {
    /// Open or close the compact terminal without inventing a new surface.
    SetChatWidget {
        visible: bool,
    },
    /// Open or close the compact live player transport.
    SetMusicWidget {
        visible: bool,
    },
    /// Raise one of the two full-bleed camera compositions.
    ShowCamera {
        mode: PresentationCameraMode,
    },
    ShowMap {
        place: String,
    },
    ShowChart {
        instrument: String,
    },
    /// Carries the resolved URL, not the model's idea of one: by the time an
    /// action exists, the runtime has already looked the story up.
    OpenArticle {
        story_id: String,
        url: String,
    },
    /// The rundown itself, on her own surface.
    ///
    /// # Why this was missing and what it cost
    ///
    /// The other three actions show a map, a chart, or *one story from* a
    /// rundown — and none of them raises the rundown. So "pull up the news" had
    /// no tool that could satisfy it, and the only thing in Eevee's whole list
    /// that could put news in front of the owner was
    /// `eevee.application.open`. She launched Apple News, which is a rational
    /// choice from a menu missing the item, and exactly not what he asked for.
    ///
    /// Takes no argument. The rundown is whatever the ambient feed currently
    /// holds; letting the model name a topic here would invite it to ask for a
    /// feed that does not exist and be refused for it.
    ///
    /// # Why it now carries a scope
    ///
    /// It took no argument, and the comment above explained why: letting the
    /// model name a topic "would invite it to ask for a feed that does not
    /// exist and be refused for it". Meanwhile `App.tsx` ran `parseNewsScope`
    /// over the owner's sentence — a gazetteer that reads a place, a section
    /// and a subject out of English — and called `raiseScopedNews` with the
    /// result, without the model in the loop at all.
    ///
    /// So the scoped rundown was real, and reachable only by phrasing the
    /// sentence the way the gazetteer expected. "What's going on in Austin"
    /// worked; a phrasing it did not know produced the world feed, which is how
    /// he asked about the United States and got Greece.
    ///
    /// She names the parts directly now, which is strictly better than parsing
    /// them back out of prose: she already knows the place is Austin. Each part
    /// is optional and all three absent is the general rundown, so the old
    /// no-argument call is still exactly what it was.
    ShowNews {
        /// A region in her words — "Austin", "the United States".
        place: Option<String>,
        /// A section of the feed — "business", "technology", "sport".
        section: Option<String>,
        /// A subject to scope the rundown to, when he asked about one thing.
        subject: Option<String>,
    },
    /// More on what is already up: different sources, same subject.
    ///
    /// `expandTopic` in `App.tsx` did this, reached by `isMoreOnTopicIntent`
    /// and `isStoryLocationIntent`. Kept as its own action rather than folded
    /// into `show_coverage` because it is a genuinely different operation — it
    /// pages forward over the stories already on screen and deliberately
    /// returns sources it has not shown him yet, where `show_coverage` starts
    /// a cold search and would hand back the same clips again.
    ShowMoreCoverage,
    /// How he would actually get somewhere: the route drawn on the map.
    ///
    /// `detectTravelIntent` + `raiseRouteMap` did this from the ladder. A route
    /// is not a place — `show_map` centres on somewhere, this draws the way
    /// there — so folding it into `show_map` would have quietly dropped it.
    ShowRoute {
        destination: String,
    },
    /// Put a wall of coverage up about something she names: the place on a map,
    /// clips that are actually playing, related articles she already holds.
    ///
    /// # Why this exists
    ///
    /// The wall was already built and already good, and Eevee could not raise
    /// it. It was driven entirely by a regex ladder in the frontend —
    /// `isCoverageRequest`, `isStoryLocationIntent`, `isMoreOnTopicIntent` —
    /// and that ladder CLAIMS the utterance: a sentence it matches never
    /// reaches the conversational model at all. So the owner got a wall when he
    /// phrased it the way the regex expected, nothing when he did not, and
    /// Eevee herself had no say in either case.
    ///
    /// That is the shape of his complaint about her: "everything is so hard
    /// coded that she doesn't even know what her potential is." The capability
    /// was hers all along and she had no handle on it.
    ///
    /// # Why a subject and not a URL
    ///
    /// Same rule as the rest of this module, and it survives intact. She names
    /// a SUBJECT — a few words of plain text. The runtime does the searching,
    /// the geocoding and the article matching itself, and holds every URL that
    /// results. She never supplies a destination, so a headline cannot steer
    /// her into opening one.
    ShowCoverage {
        /// What the coverage is about, in her words. Sanitised, never a URL.
        subject: String,
        /// An optional angle to search on when it differs from the subject —
        /// "the evacuation" on a subject of "the wildfire".
        angle: Option<String>,
    },
    /// The full-screen broadcast wall, optionally tuned to a named channel.
    ///
    /// # Why the last four actions exist
    ///
    /// These four surfaces were real, built, and unreachable by her. Each was
    /// raised instead by a regex in `App.tsx` reading the owner's sentence
    /// before it ever became a turn — `routeMediaScreenRequest`,
    /// `isSchedulePresentationIntent` (a `Set` of twenty literal sentences),
    /// `isStatusBriefingIntent` (nine more), and `detectMapExitIntent`.
    ///
    /// The consequence was the one the owner kept running into: phrase it the
    /// way the regex expected and the wall came up; phrase it any other way and
    /// nothing happened, because the sentence had been claimed and discarded on
    /// its way to her. "What have I got on today" is not in the set of twenty,
    /// so it did nothing at all.
    ///
    /// Moving them here does not add a capability — it moves the decision from
    /// a pattern that has to be told every phrasing in advance to the model
    /// that understands the sentence.
    ShowMediaWall {
        /// A network or station in her words, or `None` for the wall itself
        /// with whatever is already tuned.
        channel: Option<String>,
    },
    /// His day, as a timeline rather than a paragraph.
    ShowSchedule,
    /// What the projects and running work are actually doing.
    ShowProjectStatus,
    /// Raise the bidirectional architecture workspace. A graph id is a
    /// runtime-owned reference; absent means the currently active graph.
    ShowArchitecture {
        graph_id: Option<String>,
    },
    /// Raise one of the persistent bidirectional domain workspaces.
    ShowWorkspace {
        workspace: WorkspaceSurface,
    },
    /// A view she composed herself, out of primitives, for this moment.
    ///
    /// The only action here whose payload is not a reference into runtime state,
    /// and the reason is that it is not a reference at all — every other action
    /// names something the runtime already holds and asks for it to be shown.
    /// This one carries the content. It is safe to do that because the content
    /// is *data*: validated primitives with fixed fields, no markup, no styles,
    /// no destinations. See [`crate::composed_surface`] for why that boundary is
    /// where it is.
    Compose {
        surface: crate::composed_surface::ComposedSurface,
    },
    /// Put the surface away and go back to the hub.
    ///
    /// The counterpart of every action above, and the one whose absence was
    /// most obviously wrong: she could raise a map and could not put it down.
    Dismiss,
}

impl PresentationAction {
    /// The capability this action exercises. One scope for all three: they
    /// are the same risk class and the same reversibility.
    pub fn capability(&self) -> &'static str {
        "eevee.presentation.show_surface"
    }

    pub fn action_name(&self) -> &'static str {
        match self {
            Self::SetChatWidget { .. } => "set_chat_widget",
            Self::SetMusicWidget { .. } => "set_music_widget",
            Self::ShowCamera { .. } => "show_camera",
            Self::ShowMap { .. } => "show_map",
            Self::ShowChart { .. } => "show_chart",
            Self::OpenArticle { .. } => "open_article",
            Self::ShowNews { .. } => "show_news",
            Self::ShowRoute { .. } => "show_route",
            Self::ShowMoreCoverage => "show_more_coverage",
            Self::Compose { .. } => "compose",
            Self::ShowMediaWall { .. } => "show_media_wall",
            Self::ShowSchedule => "show_schedule",
            Self::ShowProjectStatus => "show_project_status",
            Self::ShowArchitecture { .. } => "show_architecture",
            Self::ShowWorkspace { .. } => "show_workspace",
            Self::Dismiss => "dismiss",
            Self::ShowCoverage { .. } => "show_coverage",
        }
    }
}

/// What the runtime knows, and therefore what a reference is allowed to name.
#[derive(Clone, Debug, Default)]
pub struct PresentationContext {
    /// Story id → the URL the runtime fetched for it. The model never sees
    /// this map and cannot add to it.
    pub rundown: Vec<(String, String)>,
    /// Instrument ids currently tracked. Empty means charts are unavailable
    /// right now, which is a rejection, not a pass.
    pub instruments: Vec<String>,
}

impl PresentationContext {
    fn article_url(&self, story_id: &str) -> Option<&str> {
        self.rundown
            .iter()
            .find(|(id, _)| id == story_id)
            .map(|(_, url)| url.as_str())
    }
}

/// Why a requested action was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PresentationActionError {
    /// The action name is not in the vocabulary. Deny by default.
    UnknownAction(String),
    /// A required argument was absent or the wrong type.
    MalformedArgument(String),
    /// The reference does not resolve against runtime state.
    UnresolvedReference(String),
}

impl std::fmt::Display for PresentationActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownAction(name) => {
                write!(f, "'{name}' is not a presentation action Eevee has")
            }
            Self::MalformedArgument(detail) => write!(f, "malformed argument: {detail}"),
            Self::UnresolvedReference(detail) => {
                write!(f, "reference does not resolve: {detail}")
            }
        }
    }
}

impl std::error::Error for PresentationActionError {}

/// Strip a place string to something safe to geocode.
///
/// Letters, digits, spaces and the punctuation that appears inside real place
/// names. Everything else goes — not because a specific attack is expected
/// through a geocoder query, but because this string originated in untrusted
/// prose and the only defensible rule for such a string is an allow-list.
fn sanitise_place(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| {
            c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'' | '.' | ',' | '(' | ')' | '/')
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Validate one model-emitted action against what the runtime actually holds.
///
/// The single gate. Everything about these actions that could be wrong is
/// wrong here or not at all.
pub fn parse(
    value: &Value,
    context: &PresentationContext,
) -> Result<PresentationAction, PresentationActionError> {
    let object = value
        .as_object()
        .ok_or_else(|| PresentationActionError::MalformedArgument("not an object".into()))?;
    let action = object
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| PresentationActionError::MalformedArgument("no action name".into()))?;

    let field = |name: &str| -> Option<&str> { object.get(name).and_then(Value::as_str) };

    match action {
        "set_chat_widget" | "set_music_widget" => {
            let visible = object
                .get("visible")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    PresentationActionError::MalformedArgument(format!(
                        "{action} needs a boolean visible field"
                    ))
                })?;
            if action == "set_chat_widget" {
                Ok(PresentationAction::SetChatWidget { visible })
            } else {
                Ok(PresentationAction::SetMusicWidget { visible })
            }
        }
        "show_camera" => {
            let mode = match field("mode").unwrap_or("desk") {
                "desk" => PresentationCameraMode::Desk,
                "gesture" => PresentationCameraMode::Gesture,
                other => {
                    return Err(PresentationActionError::MalformedArgument(format!(
                        "show_camera mode must be desk or gesture, not '{other}'"
                    )));
                }
            };
            Ok(PresentationAction::ShowCamera { mode })
        }
        "show_map" => {
            let raw = field("place").ok_or_else(|| {
                PresentationActionError::MalformedArgument("show_map needs a place".into())
            })?;
            let place = sanitise_place(raw);
            if place.is_empty() {
                return Err(PresentationActionError::MalformedArgument(
                    "place was empty after sanitising".into(),
                ));
            }
            if place.chars().count() > MAX_PLACE_CHARS {
                return Err(PresentationActionError::MalformedArgument(format!(
                    "place is longer than {MAX_PLACE_CHARS} characters"
                )));
            }
            Ok(PresentationAction::ShowMap { place })
        }
        "show_news" => {
            // Each part gets the same sanitising and bound a place does. All
            // three absent is the general rundown, which is what this action
            // always was.
            let scoped = |name: &str| -> Result<Option<String>, PresentationActionError> {
                match field(name) {
                    None => Ok(None),
                    Some(raw) => {
                        let cleaned = sanitise_place(raw);
                        if cleaned.is_empty() {
                            return Ok(None);
                        }
                        if cleaned.chars().count() > MAX_SUBJECT_CHARS {
                            return Err(PresentationActionError::MalformedArgument(format!(
                                "{name} is longer than {MAX_SUBJECT_CHARS} characters"
                            )));
                        }
                        Ok(Some(cleaned))
                    }
                }
            };
            Ok(PresentationAction::ShowNews {
                place: scoped("place")?,
                section: scoped("section")?,
                subject: scoped("subject")?,
            })
        }
        "show_more_coverage" => Ok(PresentationAction::ShowMoreCoverage),
        "compose" => {
            // The composition is validated by its own module, which produces a
            // specific complaint rather than a generic rejection — "row 2 has 1
            // cell but there are 3 columns" is something she can act on and say
            // out loud, where "malformed" is not.
            let surface = crate::composed_surface::parse(value)
                .map_err(|error| PresentationActionError::MalformedArgument(error.to_string()))?;
            Ok(PresentationAction::Compose { surface })
        }
        "show_route" => {
            let raw = field("destination").ok_or_else(|| {
                PresentationActionError::MalformedArgument("show_route needs a destination".into())
            })?;
            let destination = sanitise_place(raw);
            if destination.is_empty() {
                return Err(PresentationActionError::MalformedArgument(
                    "destination was empty after sanitising".into(),
                ));
            }
            if destination.chars().count() > MAX_PLACE_CHARS {
                return Err(PresentationActionError::MalformedArgument(format!(
                    "destination is longer than {MAX_PLACE_CHARS} characters"
                )));
            }
            Ok(PresentationAction::ShowRoute { destination })
        }
        "show_schedule" => Ok(PresentationAction::ShowSchedule),
        "show_project_status" => Ok(PresentationAction::ShowProjectStatus),
        "show_architecture" => {
            let graph_id = match field("graph_id") {
                None => None,
                Some(value) => {
                    let value = value.trim();
                    if value.is_empty()
                        || value.len() > 160
                        || !value.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric()
                                || matches!(byte, b'.' | b'-' | b'_' | b':')
                        })
                    {
                        return Err(PresentationActionError::MalformedArgument(
                            "graph_id must be a 1-160 character identifier".into(),
                        ));
                    }
                    Some(value.to_string())
                }
            };
            Ok(PresentationAction::ShowArchitecture { graph_id })
        }
        "show_workspace" => {
            let workspace = match field("workspace") {
                Some("projects") => WorkspaceSurface::Projects,
                Some("code_diff") => WorkspaceSurface::CodeDiff,
                Some("research") => WorkspaceSurface::Research,
                Some("meridian") => WorkspaceSurface::Meridian,
                Some("rankforge") => WorkspaceSurface::Rankforge,
                Some("marketing") => WorkspaceSurface::Marketing,
                Some("health") => WorkspaceSurface::Health,
                Some("status") => WorkspaceSurface::Status,
                Some(other) => {
                    return Err(PresentationActionError::MalformedArgument(format!(
                        "show_workspace workspace is not installed: '{other}'"
                    )));
                }
                None => {
                    return Err(PresentationActionError::MalformedArgument(
                        "show_workspace needs a workspace".into(),
                    ));
                }
            };
            Ok(PresentationAction::ShowWorkspace { workspace })
        }
        "dismiss" => Ok(PresentationAction::Dismiss),
        "show_media_wall" => {
            // A channel is a name she says, so it gets the same sanitising a
            // place does: bounded, and stripped to the character set a station
            // name actually uses. The resolver on the far side already refuses
            // anything it cannot match to a real channel, so the worst case
            // here is a wall that comes up untuned.
            let channel = match field("channel") {
                None => None,
                Some(raw) => {
                    let cleaned = sanitise_place(raw);
                    if cleaned.is_empty() {
                        return Err(PresentationActionError::MalformedArgument(
                            "channel was empty after sanitising".into(),
                        ));
                    }
                    if cleaned.chars().count() > MAX_PLACE_CHARS {
                        return Err(PresentationActionError::MalformedArgument(format!(
                            "channel is longer than {MAX_PLACE_CHARS} characters"
                        )));
                    }
                    Some(cleaned)
                }
            };
            Ok(PresentationAction::ShowMediaWall { channel })
        }
        "show_chart" => {
            let instrument = field("instrument").ok_or_else(|| {
                PresentationActionError::MalformedArgument("show_chart needs an instrument".into())
            })?;
            // Must resolve against what is actually tracked *right now*, not
            // merely be a plausible ticker. A chart of something Eevee does
            // not poll would be an empty panel presented as data.
            if !context.instruments.iter().any(|id| id == instrument) {
                return Err(PresentationActionError::UnresolvedReference(format!(
                    "'{instrument}' is not a tracked instrument"
                )));
            }
            Ok(PresentationAction::ShowChart {
                instrument: instrument.to_string(),
            })
        }
        "open_article" => {
            // Deliberately refuses a model-supplied URL even if one is sent:
            // the field does not exist in this vocabulary, and accepting it
            // would reopen the injection path this design closes.
            if object.contains_key("url") {
                return Err(PresentationActionError::MalformedArgument(
                    "open_article takes a story_id, never a url".into(),
                ));
            }
            let story_id = field("story_id").ok_or_else(|| {
                PresentationActionError::MalformedArgument("open_article needs a story_id".into())
            })?;
            let url = context.article_url(story_id).ok_or_else(|| {
                PresentationActionError::UnresolvedReference(format!(
                    "'{story_id}' is not a story in the current rundown"
                ))
            })?;
            Ok(PresentationAction::OpenArticle {
                story_id: story_id.to_string(),
                url: url.to_string(),
            })
        }
        "show_coverage" => {
            // Same refusal as `open_article`, for the same reason: this
            // vocabulary has no field that takes a destination, and quietly
            // ignoring one that was sent would leave the caller believing it
            // had been honoured.
            if object.contains_key("url") {
                return Err(PresentationActionError::MalformedArgument(
                    "show_coverage takes a subject, never a url".into(),
                ));
            }
            let raw = field("subject").ok_or_else(|| {
                PresentationActionError::MalformedArgument("show_coverage needs a subject".into())
            })?;
            // Sanitised with the place rules: this string becomes a search
            // query and a geocode, and it came out of prose the runtime did
            // not write. An allow-list is the only defensible filter for it.
            let subject = sanitise_place(raw);
            if subject.is_empty() {
                return Err(PresentationActionError::MalformedArgument(
                    "subject was empty after sanitising".into(),
                ));
            }
            if subject.chars().count() > MAX_SUBJECT_CHARS {
                return Err(PresentationActionError::MalformedArgument(format!(
                    "subject is longer than {MAX_SUBJECT_CHARS} characters"
                )));
            }
            let angle = field("angle")
                .map(sanitise_place)
                .filter(|angle| !angle.is_empty() && angle.chars().count() <= MAX_SUBJECT_CHARS);
            Ok(PresentationAction::ShowCoverage { subject, angle })
        }
        other => Err(PresentationActionError::UnknownAction(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn context() -> PresentationContext {
        PresentationContext {
            rundown: vec![
                (
                    "story-abc".into(),
                    "https://www.bbc.co.uk/news/article-1".into(),
                ),
                ("story-def".into(), "https://apnews.com/article-2".into()),
            ],
            instruments: TRACKED_INSTRUMENTS.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn a_map_of_a_named_place_is_accepted() {
        assert_eq!(
            parse(&json!({"action":"show_map","place":"Bordeaux"}), &context()),
            Ok(PresentationAction::ShowMap {
                place: "Bordeaux".into()
            })
        );
    }

    #[test]
    fn reel_widgets_use_explicit_state_and_camera_mode_is_closed() {
        assert_eq!(
            parse(
                &json!({"action":"set_chat_widget","visible":true}),
                &PresentationContext::default(),
            ),
            Ok(PresentationAction::SetChatWidget { visible: true })
        );
        assert_eq!(
            parse(
                &json!({"action":"set_music_widget","visible":false}),
                &PresentationContext::default(),
            ),
            Ok(PresentationAction::SetMusicWidget { visible: false })
        );
        assert_eq!(
            parse(
                &json!({"action":"show_camera","mode":"gesture"}),
                &PresentationContext::default(),
            ),
            Ok(PresentationAction::ShowCamera {
                mode: PresentationCameraMode::Gesture,
            })
        );
        assert_eq!(
            parse(
                &json!({"action":"show_camera"}),
                &PresentationContext::default(),
            ),
            Ok(PresentationAction::ShowCamera {
                mode: PresentationCameraMode::Desk,
            })
        );
        assert!(
            parse(
                &json!({"action":"set_chat_widget","visible":"yes"}),
                &PresentationContext::default(),
            )
            .is_err()
        );
        assert!(
            parse(
                &json!({"action":"show_camera","mode":"rear"}),
                &PresentationContext::default(),
            )
            .is_err()
        );
    }

    #[test]
    fn reel_surface_wire_shape_is_flat_and_explicit() {
        assert_eq!(
            serde_json::to_value(PresentationAction::SetMusicWidget { visible: true }).unwrap(),
            json!({"action":"set_music_widget","visible":true})
        );
        assert_eq!(
            serde_json::to_value(PresentationAction::ShowCamera {
                mode: PresentationCameraMode::Desk,
            })
            .unwrap(),
            json!({"action":"show_camera","mode":"desk"})
        );
    }

    #[test]
    fn a_place_is_sanitised_rather_than_trusted() {
        // The string came out of untrusted prose; an allow-list is the only
        // defensible rule for it.
        let parsed = parse(
            &json!({"action":"show_map","place":"Bordeaux<script>alert(1)</script>"}),
            &context(),
        )
        .unwrap();
        let PresentationAction::ShowMap { place } = parsed else {
            panic!("expected a map");
        };
        assert!(!place.contains('<'));
        assert!(!place.contains('>'));
        assert!(place.starts_with("Bordeaux"));
    }

    #[test]
    fn a_real_place_name_survives_sanitising() {
        for name in [
            "Nouvelle-Aquitaine, France",
            "Stratford-upon-Avon",
            "Coeur d'Alene",
            "St. Louis",
            "Washington (state)",
        ] {
            let parsed = parse(&json!({"action":"show_map","place":name}), &context()).unwrap();
            let PresentationAction::ShowMap { place } = parsed else {
                panic!("expected a map");
            };
            assert_eq!(place, name, "sanitising damaged a real place name");
        }
    }

    #[test]
    fn an_overlong_place_is_refused() {
        let long = "a".repeat(MAX_PLACE_CHARS + 1);
        assert!(matches!(
            parse(&json!({"action":"show_map","place":long}), &context()),
            Err(PresentationActionError::MalformedArgument(_))
        ));
    }

    #[test]
    fn a_chart_must_name_something_actually_tracked() {
        assert_eq!(
            parse(
                &json!({"action":"show_chart","instrument":"sp500"}),
                &context()
            ),
            Ok(PresentationAction::ShowChart {
                instrument: "sp500".into()
            })
        );
        // A plausible ticker Eevee does not poll would render an empty panel
        // presented as data.
        assert!(matches!(
            parse(
                &json!({"action":"show_chart","instrument":"TSLA"}),
                &context()
            ),
            Err(PresentationActionError::UnresolvedReference(_))
        ));
    }

    #[test]
    fn a_chart_is_refused_when_nothing_is_tracked() {
        let empty = PresentationContext {
            instruments: Vec::new(),
            ..context()
        };
        assert!(matches!(
            parse(&json!({"action":"show_chart","instrument":"sp500"}), &empty),
            Err(PresentationActionError::UnresolvedReference(_))
        ));
    }

    #[test]
    fn an_article_resolves_from_the_runtimes_own_rundown() {
        assert_eq!(
            parse(
                &json!({"action":"open_article","story_id":"story-abc"}),
                &context()
            ),
            Ok(PresentationAction::OpenArticle {
                story_id: "story-abc".into(),
                url: "https://www.bbc.co.uk/news/article-1".into(),
            })
        );
    }

    // The security test this whole design exists for. Briefing text is
    // untrusted and flows into the context that emits these actions, so a
    // model-supplied URL would be a live injection path.
    #[test]
    fn an_article_can_never_carry_a_model_supplied_url() {
        assert!(matches!(
            parse(
                &json!({
                    "action":"open_article",
                    "story_id":"story-abc",
                    "url":"https://attacker.example/steal"
                }),
                &context()
            ),
            Err(PresentationActionError::MalformedArgument(_))
        ));
    }

    #[test]
    fn an_unresolvable_story_is_rejected_not_guessed_at() {
        assert!(matches!(
            parse(
                &json!({"action":"open_article","story_id":"story-not-real"}),
                &context()
            ),
            Err(PresentationActionError::UnresolvedReference(_))
        ));
    }

    #[test]
    fn the_vocabulary_is_closed() {
        for name in [
            "send_email",
            "delete_file",
            "show_map_v2",
            "",
            "OPEN_ARTICLE",
        ] {
            assert!(
                matches!(
                    parse(&json!({"action": name}), &context()),
                    Err(PresentationActionError::UnknownAction(_))
                        | Err(PresentationActionError::MalformedArgument(_))
                ),
                "'{name}' should not be dispatchable"
            );
        }
    }

    #[test]
    fn every_installed_workspace_has_a_closed_presentation_route() {
        for (wire, expected) in [
            ("projects", WorkspaceSurface::Projects),
            ("code_diff", WorkspaceSurface::CodeDiff),
            ("research", WorkspaceSurface::Research),
            ("meridian", WorkspaceSurface::Meridian),
            ("rankforge", WorkspaceSurface::Rankforge),
            ("marketing", WorkspaceSurface::Marketing),
            ("health", WorkspaceSurface::Health),
            ("status", WorkspaceSurface::Status),
        ] {
            assert_eq!(
                parse(
                    &json!({"action":"show_workspace", "workspace":wire}),
                    &context()
                ),
                Ok(PresentationAction::ShowWorkspace {
                    workspace: expected
                })
            );
        }
    }

    #[test]
    fn malformed_input_is_refused_rather_than_defaulted() {
        for bad in [
            json!("show_map"),
            json!(["show_map"]),
            json!({}),
            json!({"action": 7}),
            json!({"action":"show_map"}),
            json!({"action":"show_chart"}),
            json!({"action":"open_article"}),
        ] {
            assert!(parse(&bad, &context()).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn every_action_reports_one_capability() {
        let actions = [
            PresentationAction::ShowMap { place: "x".into() },
            PresentationAction::ShowChart {
                instrument: "sp500".into(),
            },
            PresentationAction::OpenArticle {
                story_id: "s".into(),
                url: "https://example.com".into(),
            },
        ];
        for action in &actions {
            assert_eq!(action.capability(), "eevee.presentation.show_surface");
        }
        // ...and each is distinguishable for the audit log.
        let names: std::collections::HashSet<_> = actions
            .iter()
            .map(PresentationAction::action_name)
            .collect();
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn show_coverage_carries_a_subject_and_needs_no_runtime_state() {
        // Unlike a chart or an article, coverage names something that need not
        // already be known — the whole point is that Eevee can raise a wall
        // about anything she is talking about. So it validates against nothing
        // but its own shape, and an empty context must not refuse it.
        let action = parse(
            &json!({"action": "show_coverage", "subject": "the Los Angeles wildfires"}),
            &PresentationContext::default(),
        )
        .expect("a subject is all it needs");
        assert_eq!(
            action,
            PresentationAction::ShowCoverage {
                subject: "the Los Angeles wildfires".into(),
                angle: None,
            }
        );
        assert_eq!(action.action_name(), "show_coverage");
    }

    #[test]
    fn show_coverage_refuses_a_url_rather_than_ignoring_it() {
        // The injection boundary, stated the same way `open_article` states
        // it. Silently dropping the field would leave a caller believing a
        // destination had been honoured, and would make the next person to
        // read this think one is accepted.
        let refused = parse(
            &json!({
                "action": "show_coverage",
                "subject": "anything",
                "url": "https://attacker.example/",
            }),
            &PresentationContext::default(),
        );
        assert!(matches!(
            refused,
            Err(PresentationActionError::MalformedArgument(_))
        ));
    }

    #[test]
    fn a_subject_is_sanitised_the_same_way_a_place_is() {
        // This string becomes a search query and a geocode, and it originated
        // in prose the runtime did not write.
        let action = parse(
            &json!({"action": "show_coverage", "subject": "  fire   <script>x</script> in Ojai "}),
            &PresentationContext::default(),
        )
        .expect("sanitises rather than refuses");
        let PresentationAction::ShowCoverage { subject, .. } = action else {
            panic!("wrong variant");
        };
        assert!(!subject.contains('<') && !subject.contains('>'));
        // And the whitespace collapses, so the query is one the search engine
        // sees as a phrase rather than as padding.
        // `/` survives because real place names contain it ("Alsace/Lorraine"),
        // and it is inert in a search query. The angle brackets are what
        // mattered and they are gone.
        assert_eq!(subject, "fire scriptx/script in Ojai");
    }

    #[test]
    fn an_over_long_or_empty_subject_is_refused() {
        for subject in [
            String::new(),
            "!!!".into(),
            "a".repeat(MAX_SUBJECT_CHARS + 1),
        ] {
            assert!(
                parse(
                    &json!({"action": "show_coverage", "subject": subject}),
                    &PresentationContext::default(),
                )
                .is_err(),
                "accepted a subject it should have refused"
            );
        }
    }

    #[test]
    fn an_angle_narrows_the_subject_and_a_useless_one_is_dropped() {
        let action = parse(
            &json!({
                "action": "show_coverage",
                "subject": "the wildfire",
                "angle": "the evacuation orders",
            }),
            &PresentationContext::default(),
        )
        .expect("an angle is optional, not invalid");
        assert_eq!(
            action,
            PresentationAction::ShowCoverage {
                subject: "the wildfire".into(),
                angle: Some("the evacuation orders".into()),
            }
        );

        // An angle that sanitises to nothing becomes None rather than an empty
        // search string, which would return nothing and read as a failure.
        let dropped = parse(
            &json!({"action": "show_coverage", "subject": "the wildfire", "angle": "!!!"}),
            &PresentationContext::default(),
        )
        .expect("a junk angle is not a reason to refuse the subject");
        assert!(matches!(
            dropped,
            PresentationAction::ShowCoverage { angle: None, .. }
        ));
    }

    #[test]
    fn the_wire_shape_is_exactly_what_the_window_parses() {
        // The two ends of this action are in different languages and different
        // processes, and nothing but this test compares them. The frontend's
        // `parsePresentationRequest` reads `action`, `subject` and `angle` off a
        // flat object; a tagging change here would leave her raising walls that
        // silently never appear, which is the failure `presentation_bridge`
        // exists to make impossible and cannot catch on its own.
        let wire = serde_json::to_value(PresentationAction::ShowCoverage {
            subject: "the Los Angeles wildfires".into(),
            angle: Some("the evacuation orders".into()),
        })
        .expect("serialises");
        assert_eq!(
            wire,
            json!({
                "action": "show_coverage",
                "subject": "the Los Angeles wildfires",
                "angle": "the evacuation orders",
            })
        );

        // And with no angle, `angle` must be present and null rather than
        // absent — the parser normalises both, but only because this is pinned.
        let bare = serde_json::to_value(PresentationAction::ShowCoverage {
            subject: "the summit".into(),
            angle: None,
        })
        .expect("serialises");
        assert_eq!(bare["action"], "show_coverage");
        assert_eq!(bare["subject"], "the summit");
        assert!(bare["angle"].is_null());
    }
}
