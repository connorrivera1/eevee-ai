use serde::{Deserialize, Serialize};

use crate::ConversationIntent;

/// A capability advertised to Eevee's central router. Availability is kept
/// explicit so the conversational layer cannot claim that a worker ran when
/// no adapter is installed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EeveeWorker {
    YoutubeAutomation,
    WebScouting,
    GeneralSpecialist,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "route", rename_all = "snake_case")]
pub enum EeveeRoute {
    Direct,
    Worker {
        worker: EeveeWorker,
        available: bool,
        reason: String,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct EeveeCoreRouter {
    pub youtube_automation_available: bool,
    pub web_scouting_available: bool,
    pub general_specialist_available: bool,
}

impl EeveeCoreRouter {
    pub fn route(&self, request: &str) -> EeveeRoute {
        let intent = ConversationIntent::classify(request);
        if intent != ConversationIntent::TaskAssignment {
            return EeveeRoute::Direct;
        }

        let normalized = request.to_ascii_lowercase();
        let (worker, available, reason) = if contains_any(
            &normalized,
            &[
                "youtube",
                "video channel",
                "upload video",
                "publish video",
                "ranking video",
                "ranking short",
                "shorts",
            ],
        ) {
            (
                EeveeWorker::YoutubeAutomation,
                self.youtube_automation_available,
                "The request requires YouTube automation",
            )
        } else if contains_any(
            &normalized,
            &["research", "web", "website", "browse", "look up", "scout"],
        ) {
            (
                EeveeWorker::WebScouting,
                self.web_scouting_available,
                "The request requires web scouting",
            )
        } else {
            (
                EeveeWorker::GeneralSpecialist,
                self.general_specialist_available,
                "The request requires specialized execution",
            )
        };

        EeveeRoute::Worker {
            worker,
            available,
            reason: reason.into(),
        }
    }
}

fn contains_any(value: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| value.contains(term))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_stays_with_eevee() {
        assert_eq!(
            EeveeCoreRouter::default().route("What do you think about this idea?"),
            EeveeRoute::Direct
        );
    }

    #[test]
    fn ranking_short_requests_route_to_youtube_automation() {
        let router = EeveeCoreRouter {
            youtube_automation_available: true,
            ..EeveeCoreRouter::default()
        };
        assert_eq!(
            router.route("Make a ranking short about the funniest pranks ever"),
            EeveeRoute::Worker {
                worker: EeveeWorker::YoutubeAutomation,
                available: true,
                reason: "The request requires YouTube automation".into(),
            }
        );
    }

    #[test]
    fn specialized_tasks_are_routed_without_faking_availability() {
        assert_eq!(
            EeveeCoreRouter::default().route("Research the latest camera reviews on the web"),
            EeveeRoute::Worker {
                worker: EeveeWorker::WebScouting,
                available: false,
                reason: "The request requires web scouting".into(),
            }
        );
        assert_eq!(
            EeveeCoreRouter::default().route("Publish this video to YouTube"),
            EeveeRoute::Worker {
                worker: EeveeWorker::YoutubeAutomation,
                available: false,
                reason: "The request requires YouTube automation".into(),
            }
        );
    }
}
