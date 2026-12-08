from __future__ import annotations

import tempfile
from pathlib import Path
from unittest import mock

from rf import analytics
from rf.experiments import experiment_from_profile, materialize_project_experiment
from rf.retention import attach_retention_score
from rf.sourcing import _select_retention_candidates


def _jidion_payload() -> dict:
    return {
        "slug": "ranking-funniest-jidion-moments-20260810",
        "platform": "tiktok",
        "observed_at": "2026-08-10T12:00:00+00:00",
        "organic_views": 14_500,
        "promoted_views": 0,
        "likes": 843,
        "comments": 4,
        "shares": 14,
        "saves": 165,
        "new_followers": 187,
        "average_watch_seconds": 11.5,
        "average_percentage_viewed": 15,
        "full_video_completion_rate": 1.14,
        "traffic_source": {"for_you": 91.7},
        "video_duration_seconds": 75,
        "creator_topic": "Funniest Jidion Moments",
        "experiment_configuration": experiment_from_profile(
            "top5-control", platform="tiktok", topic="Funniest Jidion Moments"
        ).to_dict(),
    }


def test_jidion_metrics_are_organic_and_classified_as_high_follow_low_retention():
    with tempfile.TemporaryDirectory() as directory, mock.patch.object(
        analytics, "ANALYTICS_DB", Path(directory) / "analytics.db"
    ):
        stored = analytics.record_performance(_jidion_payload())

    assert stored["promoted_views"] == 0
    assert stored["followers_per_1000_views"] == 12.8966
    assert stored["average_percentage_viewed"] == 15.0
    assert "HIGH_FOLLOW_LOW_RETENTION" in stored["classifications"]
    assert "BREAKOUT" not in stored["classifications"]


def test_platform_experiment_recommendations_never_cross_contaminate():
    with tempfile.TemporaryDirectory() as directory, mock.patch.object(
        analytics, "ANALYTICS_DB", Path(directory) / "analytics.db"
    ):
        for platform, experiment_id in (("tiktok", "top3-retention-core"), ("youtube", "top5-control")):
            for index in range(3):
                analytics.record_performance(
                    {
                        "slug": f"{platform}-{index}",
                        "platform": platform,
                        "observed_at": f"2026-08-10T12:0{index}:00+00:00",
                        "organic_views": 10_000,
                        "new_followers": 120,
                        "average_percentage_viewed": 55,
                        "full_video_completion_rate": 12,
                        "video_duration_seconds": 24,
                        "experiment_configuration": experiment_from_profile(
                            experiment_id, platform=platform, topic="Funniest Jidion Moments"
                        ).to_dict(),
                    }
                )

        assert analytics.recommended_experiment_profile(platform="tiktok") == "top3-retention-core"
        assert analytics.recommended_experiment_profile(platform="youtube") == "top5-control"


def test_project_experiment_defaults_to_a_one_minute_top_five_and_is_durable():
    project = {"slug": "new-project", "topic": "Funniest Jidion Moments"}
    experiment = materialize_project_experiment(project)

    assert experiment.ranking_count == 5
    assert project["experiment"]["ranking_count"] == 5
    assert project["experiment"]["selection_pool_size"] >= 8
    assert experiment.target_duration_seconds == 62
    assert experiment.duration_range == (60, 65)
    assert experiment.first_frame_strategy == "unobscured_direct_payoff"


def test_retention_selection_penalizes_dead_setup_and_prefers_immediate_payoff():
    slow = attach_retention_score(
        {"file": "slow.mp4", "caption": "LONG SETUP", "punch_offset": 6.5, "clip_seconds": 14},
        "Funniest Jidion Moments",
    )
    fast = attach_retention_score(
        {"file": "fast.mp4", "caption": "HE ACTUALLY DID IT", "punch_offset": 0.4, "clip_seconds": 7},
        "Funniest Jidion Moments",
    )

    selected = _select_retention_candidates([slow, fast], 1)

    assert fast["retention_score"] > slow["retention_score"]
    assert selected[0]["file"] == "fast.mp4"
