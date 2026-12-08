"""Retention-format experiments for RankForge ranking Shorts.

An experiment is intentionally stored with the project before sourcing starts.
That makes a published video's performance attributable to the exact format
which produced it, rather than to whatever the current defaults happen to be.
"""

from __future__ import annotations

import hashlib
from dataclasses import dataclass
from typing import Any, Mapping


EXPERIMENT_SCHEMA_VERSION = 1
PLATFORMS = frozenset({"tiktok", "youtube"})
from rf import config as _config

RANKING_COUNTS = frozenset({3, 4, 5})
DURATION_BANDS: dict[str, tuple[int, int, int]] = {
    "20_25": (20, 25, 23),
    "25_35": (25, 35, 30),
    "35_45": (35, 45, 40),
    # New production floor: the owner wants complete one-minute rankings, but
    # no padded 75-second reels. Five 14–16 second beats plus the quick #1
    # reaction fit naturally inside this narrow band.
    "60_65": (60, 65, 62),
}
CTA_VARIANTS = frozenset({"none", "follow"})
OPEN_LOOP_VARIANTS = frozenset({"none", "wait_for_1", "number_one_is_insane"})
FIRST_FRAME_STRATEGIES = frozenset(
    {"direct_hook", "direct_action", "unobscured_direct_payoff"}
)
TITLE_PLACEMENTS = frozenset({"top_overlay", "upper_left", "delayed_upper_left"})
PACING_PROFILES = frozenset({"tight", "measured"})


class ExperimentConfigurationError(ValueError):
    """The requested experiment cannot make a compliant ranking short."""


def creator_category(topic: str) -> str:
    """Return the current coarse category without inventing a creator roster."""

    # The current RankForge topic model is creator-led.  Keep this explicit so
    # a future non-creator category can be analysed separately rather than
    # being silently mixed with creator rankings.
    return "creator" if str(topic).strip() else "unknown"


@dataclass(frozen=True)
class ExperimentConfig:
    """The complete, serialisable creative configuration for one render."""

    experiment_id: str
    platform: str = "tiktok"
    ranking_count: int = 5
    duration_band: str = "60_65"
    target_duration_seconds: int = 62
    cta_variant: str = "none"
    open_loop_variant: str = "wait_for_1"
    first_frame_strategy: str = "unobscured_direct_payoff"
    title_placement: str = "delayed_upper_left"
    creator_category: str = "creator"
    pacing_profile: str = "tight"
    selection_pool_size: int = 7
    max_event_gap_seconds: float = 3.0
    schema_version: int = EXPERIMENT_SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.platform not in PLATFORMS:
            raise ExperimentConfigurationError(
                f"unsupported platform: {self.platform!r}"
            )
        if self.ranking_count not in RANKING_COUNTS:
            raise ExperimentConfigurationError(
            "ranking_count must be a controlled Top 3, Top 4, or Top 5 experiment"
            )
        if self.duration_band not in DURATION_BANDS:
            raise ExperimentConfigurationError(
                f"unsupported duration band: {self.duration_band!r}"
            )
        low, high, _target = DURATION_BANDS[self.duration_band]
        if not low <= self.target_duration_seconds <= high:
            raise ExperimentConfigurationError(
                "target duration must stay inside its declared duration band"
            )
        if self.cta_variant not in CTA_VARIANTS:
            raise ExperimentConfigurationError(f"unsupported CTA: {self.cta_variant!r}")
        if self.open_loop_variant not in OPEN_LOOP_VARIANTS:
            raise ExperimentConfigurationError(
                f"unsupported open loop: {self.open_loop_variant!r}"
            )
        if self.first_frame_strategy not in FIRST_FRAME_STRATEGIES:
            raise ExperimentConfigurationError(
                f"unsupported first-frame strategy: {self.first_frame_strategy!r}"
            )
        if self.title_placement not in TITLE_PLACEMENTS:
            raise ExperimentConfigurationError(
                f"unsupported title placement: {self.title_placement!r}"
            )
        if self.pacing_profile not in PACING_PROFILES:
            raise ExperimentConfigurationError(
                f"unsupported pacing profile: {self.pacing_profile!r}"
            )
        if self.selection_pool_size < self.ranking_count:
            raise ExperimentConfigurationError(
                "selection pool must contain at least as many clips as the ranking"
            )
        if not 1.0 <= float(self.max_event_gap_seconds) <= 5.0:
            raise ExperimentConfigurationError("max event gap must be 1–5 seconds")

        # An arm has to be reachable with the clips the pipeline actually cuts.
        #
        # Sourcing downloads every clip at exactly `MAX_SEGMENT_SECONDS`, and
        # rank #1 is cut at its short post-payoff reaction because the finale
        # ends on its payoff rather than an outro. So the longest episode a
        # ranking can produce is (count - 1) full clips plus a finale that is
        # usually near its floor.
        #
        # `top3-extended` — 3 clips in a 35-45s band — cannot reach 35s: two
        # 14s clips plus a ~5s finale is 33s. On 2026-08-10 the CoryxKenshin
        # episode drew that arm, sourced and rendered perfectly, and was
        # refused at the staging gate on arithmetic. The slot went unpublished
        # and the failure read like thin sourcing rather than a config that
        # could never work.
        #
        # Checked against the FLOOR the finale can fall to, not its allocation,
        # because where the payoff lands is not knowable when the arm is chosen.
        # An arm that only passes when the payoff happens to sit at the very end
        # of its clip is an arm that fails most nights.
        reachable = (
            _config.MAX_SEGMENT_SECONDS * (self.ranking_count - 1)
            + _config.MIN_FINALE_SECONDS
        )
        low, _high, _target = DURATION_BANDS[self.duration_band]
        if reachable < low:
            raise ExperimentConfigurationError(
                f"a {self.ranking_count}-clip ranking reaches at most "
                f"{reachable:.0f}s with {_config.MAX_SEGMENT_SECONDS:.0f}s clips, "
                f"so it can never satisfy the {self.duration_band} band"
            )

    @property
    def duration_range(self) -> tuple[int, int]:
        low, high, _target = DURATION_BANDS[self.duration_band]
        return low, high

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "experiment_id": self.experiment_id,
            "platform": self.platform,
            "ranking_count": self.ranking_count,
            "duration_band": self.duration_band,
            "target_duration_seconds": self.target_duration_seconds,
            "cta_variant": self.cta_variant,
            "open_loop_variant": self.open_loop_variant,
            "first_frame_strategy": self.first_frame_strategy,
            "title_placement": self.title_placement,
            "creator_category": self.creator_category,
            "pacing_profile": self.pacing_profile,
            "selection_pool_size": self.selection_pool_size,
            "max_event_gap_seconds": self.max_event_gap_seconds,
        }

    @classmethod
    def from_mapping(cls, value: Mapping[str, Any]) -> "ExperimentConfig":
        band = str(value.get("duration_band") or "60_65")
        target = value.get("target_duration_seconds")
        if target is None:
            target = DURATION_BANDS.get(band, DURATION_BANDS["60_65"])[2]
        ranking_count = int(value.get("ranking_count") or 5)
        return cls(
            experiment_id=str(value.get("experiment_id") or "top5-minute-core"),
            platform=str(value.get("platform") or "tiktok").casefold(),
            ranking_count=ranking_count,
            duration_band=band,
            target_duration_seconds=int(target),
            cta_variant=str(value.get("cta_variant") or "none"),
            open_loop_variant=str(value.get("open_loop_variant") or "wait_for_1"),
            first_frame_strategy=str(
                value.get("first_frame_strategy") or "unobscured_direct_payoff"
            ),
            title_placement=str(value.get("title_placement") or "delayed_upper_left"),
            creator_category=str(value.get("creator_category") or "creator"),
            pacing_profile=str(value.get("pacing_profile") or "tight"),
            selection_pool_size=int(value.get("selection_pool_size") or max(7, ranking_count)),
            max_event_gap_seconds=float(value.get("max_event_gap_seconds") or 3.0),
            schema_version=int(value.get("schema_version") or EXPERIMENT_SCHEMA_VERSION),
        )


# One-minute production is a five-beat format. The older short profiles stay
# readable for historical analytics, but automatic/new work only rotates these
# 60–65 second profiles. That preserves a real climb without pretending five
# source moments can be reduced to a 30-second reel.
_PROFILES: dict[str, dict[str, Any]] = {
    "top5-minute-core": {
        "ranking_count": 5,
        "duration_band": "60_65",
        "target_duration_seconds": 62,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 8,
    },
    "top5-minute-cta-loop": {
        "ranking_count": 5,
        "duration_band": "60_65",
        "target_duration_seconds": 62,
        "cta_variant": "follow",
        "open_loop_variant": "number_one_is_insane",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 8,
    },
    "top5-minute-no-loop": {
        "ranking_count": 5,
        "duration_band": "60_65",
        "target_duration_seconds": 60,
        "cta_variant": "none",
        "open_loop_variant": "none",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 8,
    },
    "top5-minute-measured": {
        "ranking_count": 5,
        "duration_band": "60_65",
        "target_duration_seconds": 65,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "measured",
        "selection_pool_size": 8,
    },
    "top4-retention-core": {
        "ranking_count": 4,
        "duration_band": "25_35",
        "target_duration_seconds": 33,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 7,
    },
    "top4-cta-loop": {
        "ranking_count": 4,
        "duration_band": "25_35",
        "target_duration_seconds": 33,
        "cta_variant": "follow",
        "open_loop_variant": "number_one_is_insane",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 7,
    },
    "top4-no-loop": {
        "ranking_count": 4,
        "duration_band": "25_35",
        "target_duration_seconds": 31,
        "cta_variant": "none",
        "open_loop_variant": "none",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 7,
    },
    "top4-measured": {
        "ranking_count": 4,
        "duration_band": "25_35",
        "target_duration_seconds": 35,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "measured",
        "selection_pool_size": 7,
    },
    "top3-retention-core": {
        "ranking_count": 3,
        "duration_band": "25_35",
        "target_duration_seconds": 30,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 5,
    },
    "top3-short-no-loop": {
        "ranking_count": 3,
        "duration_band": "20_25",
        "target_duration_seconds": 23,
        "cta_variant": "none",
        "open_loop_variant": "none",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 5,
    },
    "top3-cta-loop": {
        "ranking_count": 3,
        "duration_band": "25_35",
        "target_duration_seconds": 30,
        "cta_variant": "follow",
        "open_loop_variant": "number_one_is_insane",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 5,
    },
    "top3-extended": {
        "ranking_count": 3,
        # Three source moments that end immediately after #1's payoff cannot
        # honestly fill 40 seconds without padding.  Keep this the longest
        # Top 3 treatment that still prefers retention; the separate Top 5
        # control preserves the 35–45s comparison when footage justifies it.
        "duration_band": "25_35",
        "target_duration_seconds": 35,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "measured",
        "selection_pool_size": 5,
    },
    "top5-control": {
        "ranking_count": 5,
        "duration_band": "35_45",
        "target_duration_seconds": 40,
        "cta_variant": "none",
        "open_loop_variant": "wait_for_1",
        "first_frame_strategy": "unobscured_direct_payoff",
        "title_placement": "delayed_upper_left",
        "pacing_profile": "tight",
        "selection_pool_size": 7,
    },
}
_DEFAULT_EXPLORATION = (
    "top5-minute-core",
    "top5-minute-cta-loop",
    "top5-minute-no-loop",
    "top5-minute-measured",
)


def _is_current_production_profile(profile_id: str) -> bool:
    fields = _PROFILES.get(profile_id)
    return bool(fields and fields.get("duration_band") == "60_65")


def profile_ids(*, include_top5: bool = True) -> tuple[str, ...]:
    return tuple(
        profile_id
        for profile_id in _PROFILES
        if include_top5 or _PROFILES[profile_id]["ranking_count"] != 5
    )


def experiment_from_profile(
    profile_id: str,
    *,
    platform: str = "tiktok",
    topic: str = "",
) -> ExperimentConfig:
    try:
        fields = _PROFILES[profile_id]
    except KeyError as error:
        raise ExperimentConfigurationError(
            f"unknown experiment profile: {profile_id!r}"
        ) from error
    return ExperimentConfig(
        experiment_id=profile_id,
        platform=platform.casefold(),
        creator_category=creator_category(topic),
        **fields,
    )


def _deterministic_profile(slug: str) -> str:
    digest = hashlib.sha256(slug.encode("utf-8", "replace")).digest()
    return _DEFAULT_EXPLORATION[digest[0] % len(_DEFAULT_EXPLORATION)]


def assign_experiment(
    *,
    slug: str,
    topic: str,
    platform: str = "tiktok",
    profile_id: str | None = None,
) -> ExperimentConfig:
    """Choose a platform-local winner when evidence is sufficient.

    Until a platform has enough organic observations, this rotates the current
    one-minute Top 5 production treatments. A historic short-format winner is
    retained in analytics, but may not override the current one-minute
    production requirement.
    """

    chosen = profile_id
    if chosen is None:
        try:
            from .analytics import recommended_experiment_profile

            chosen = recommended_experiment_profile(
                platform=platform,
                creator_category=creator_category(topic),
            )
        except (ImportError, OSError, RuntimeError, ValueError):
            # New machine/no database is an expected state, not a reason to
            # stop production. The deterministic Top 4 rotation is explicit
            # and still recorded with the render.
            chosen = None
    if chosen is not None and not _is_current_production_profile(chosen):
        chosen = None
    return experiment_from_profile(
        chosen or _deterministic_profile(slug),
        platform=platform,
        topic=topic,
    )


def experiment_from_project(project: Mapping[str, Any]) -> ExperimentConfig:
    raw = project.get("experiment")
    if isinstance(raw, Mapping):
        return ExperimentConfig.from_mapping(raw)
    return assign_experiment(
        slug=str(project.get("slug") or "rankforge-project"),
        topic=str(project.get("topic") or ""),
        platform=str(project.get("platform") or "tiktok"),
    )


def materialize_project_experiment(project: dict[str, Any]) -> ExperimentConfig:
    """Return and persist a project experiment without changing old projects' API."""

    experiment = experiment_from_project(project)
    if project.get("experiment") != experiment.to_dict():
        project["experiment"] = experiment.to_dict()
    return experiment
