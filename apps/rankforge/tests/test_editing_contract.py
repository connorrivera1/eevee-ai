"""Focused contract tests for RankForge's local edit graph."""

from __future__ import annotations

import random
import unittest
from unittest import mock

from rf.editing import (
    _ENCODE,
    _final_audio_graph,
    _rank_label,
    _ranked_retention_pool,
    _require_episode_duration,
    _resolve_segment_timing,
    _segment_audio_graph,
    _source_credit_text,
)


class EditingContractTests(unittest.TestCase):
    def test_finished_episode_must_fit_the_retention_duration_ceiling(self) -> None:
        _require_episode_duration(60.0)
        _require_episode_duration(65.0)

        with self.assertRaises(SystemExit):
            _require_episode_duration(59.999)
        with self.assertRaises(SystemExit):
            _require_episode_duration(65.001)

    def test_reviewed_label_precedes_generic_fallback_caption(self) -> None:
        self.assertEqual(
            _rank_label(
                {"label": "TINY MAILBOX", "title": "Long remote title"},
                {"caption": "GENERIC FALLBACK 😂"},
                1,
            ),
            "TINY MAILBOX",
        )

    def test_source_credit_does_not_claim_creative_commons(self) -> None:
        credit = _source_credit_text("Funny © Creator")

        self.assertEqual(credit, "SOURCE Funny Creator")
        self.assertNotIn("cc ", credit.casefold())

    def test_segment_mix_has_non_boosting_peak_limiter(self) -> None:
        graph = ";".join(
            _segment_audio_graph(
                "[0:a]", source_len=5.8, output_len=5.8, punch_ms=2400
            )
        )

        self.assertIn(
            "amix=inputs=3:duration=first:normalize=0:dropout_transition=0",
            graph,
        )
        self.assertIn("alimiter=limit=0.891251", graph)
        self.assertIn("level=disabled", graph)

    def test_final_mix_ducks_music_and_normalizes_delivery_audio(self) -> None:
        graph = _final_audio_graph(with_music=True)

        self.assertIn("sidechaincompress=", graph)
        self.assertIn("[0:a]asplit=2[program][dialogue_key]", graph)
        self.assertIn("volume=0.10", graph)
        self.assertIn("loudnorm=I=-15:LRA=7:TP=-1.5", graph)
        self.assertIn("alimiter=limit=0.891251", graph)
        self.assertTrue(graph.endswith("[aout]"))

    def test_no_music_path_still_uses_same_delivery_targets(self) -> None:
        graph = _final_audio_graph(with_music=False)

        self.assertEqual(
            graph,
            "[0:a]loudnorm=I=-15:LRA=7:TP=-1.5,"
            "alimiter=limit=0.891251:attack=5:release=50:"
            "level=disabled[aout]",
        )

    def test_curated_timing_overrides_detected_peak(self) -> None:
        start, punch, peak, provenance = _resolve_segment_timing(
            {"segment_start": 10.0, "peak_seconds": 13.25},
            duration=30.0,
            actual_len=5.8,
            detected_peak=2.0,
            rng=random.Random(1),
        )

        self.assertEqual(start, 10.0)
        self.assertEqual(peak, 13.25)
        self.assertEqual(punch, 3.25)
        self.assertEqual(
            provenance,
            {
                "timing_curated": True,
                "segment_start_source": "curated",
                "peak_source": "curated",
                # A curator-provided peak is safe for a punch effect; a raw
                # audio onset is not.
                "punch_source": "curated",
                "opening_hook": False,
                "first_frame_strategy": None,
            },
        )

    def test_curated_start_is_clamped_to_media_bounds(self) -> None:
        start, punch, peak, provenance = _resolve_segment_timing(
            {"segment_start": 28.0},
            duration=30.0,
            actual_len=5.8,
            detected_peak=29.0,
            rng=random.Random(1),
        )

        self.assertAlmostEqual(start, 24.2)
        self.assertAlmostEqual(punch, 4.8)
        self.assertEqual(peak, 29.0)
        self.assertTrue(provenance["timing_curated"])

    def test_output_codec_and_vertical_frame_contract_is_preserved(self) -> None:
        joined = " ".join(_ENCODE)

        self.assertIn("-c:v libx264", joined)
        self.assertIn("-pix_fmt yuv420p", joined)
        self.assertIn("-c:a aac", joined)
        self.assertIn("-ac 2", joined)

    def test_opening_rank_starts_on_the_hook_not_a_setup(self) -> None:
        start, punch, peak, provenance = _resolve_segment_timing(
            {},
            duration=20.0,
            actual_len=8.0,
            detected_peak=6.0,
            rng=random.Random(1),
            opening_hook=True,
            first_frame_strategy="direct_hook",
        )

        self.assertAlmostEqual(start, 5.55)
        self.assertAlmostEqual(punch, 0.45)
        self.assertEqual(peak, 6.0)
        self.assertTrue(provenance["opening_hook"])
        self.assertEqual(provenance["first_frame_strategy"], "direct_hook")

    def test_unobscured_opening_anchors_on_the_judged_payoff(self) -> None:
        """The first frame must be the selected joke, not arbitrary pre-roll."""

        start, punch, peak, provenance = _resolve_segment_timing(
            {"punch_offset": 6.0},
            duration=20.0,
            actual_len=8.0,
            # Deliberately different: this used to control the opening even
            # though the transcript judge had marked the actual joke at 6s.
            detected_peak=2.0,
            rng=random.Random(1),
            opening_hook=True,
            first_frame_strategy="unobscured_direct_payoff",
        )

        self.assertAlmostEqual(start, 5.85)
        self.assertAlmostEqual(punch, 0.15)
        self.assertEqual(peak, 2.0)
        self.assertEqual(provenance["punch_source"], "judged")

    def test_opening_reveal_sfx_can_be_delayed_behind_source_audio(self) -> None:
        graph = ";".join(
            _segment_audio_graph(
                "[0:a]",
                source_len=8.0,
                output_len=8.0,
                punch_ms=150,
                reveal_delay_ms=450,
            )
        )

        self.assertIn("[1:a]adelay=450|450", graph)

    def test_detected_audio_peak_does_not_authorise_a_punch_effect(self) -> None:
        _start, _punch, _peak, provenance = _resolve_segment_timing(
            {},
            duration=20.0,
            actual_len=8.0,
            detected_peak=5.0,
            rng=random.Random(1),
        )
        graph = ";".join(
            _segment_audio_graph(
                "[0:a]",
                source_len=8.0,
                output_len=8.0,
                punch_ms=5_000,
                include_reveal=False,
                include_punch=False,
            )
        )

        self.assertEqual(provenance["punch_source"], "detected")
        self.assertNotIn("[2:a]", graph)
        self.assertEqual(graph.split(";")[-1], "[ca]anull[aout]")

    def test_audio_jump_cut_shortens_the_bed_without_losing_the_payoff(self) -> None:
        graph = ";".join(
            _segment_audio_graph(
                "[0:a]",
                source_len=8.0,
                output_len=7.4,
                punch_ms=4_000,
                jump_cut=(1.7, 2.3),
            )
        )

        self.assertIn("atrim=0:1.700", graph)
        self.assertIn("atrim=start=2.300:end=8.000", graph)
        self.assertIn("concat=n=2:v=0:a=1[ca]", graph)

    def test_top_three_comes_from_the_retention_pool_before_rank_labels(self) -> None:
        clips = [
            {"file": "slow.mp4", "retention_score": 42},
            {"file": "strong.mp4", "retention_score": 91},
            {"file": "stronger.mp4", "retention_score": 88},
            {"file": "best.mp4", "retention_score": 86},
        ]
        with mock.patch("rf.editing.rank_clips", return_value=None):
            selected = _ranked_retention_pool("Funniest Jidion Moments", clips, 3)

        self.assertEqual(
            [clip["file"] for clip in selected],
            ["strong.mp4", "stronger.mp4", "best.mp4"],
        )


if __name__ == "__main__":
    unittest.main()


def test_the_header_never_runs_off_the_frame():
    """The owner watched the first real episode and the title was cut off.

    It read "ANKING FUNNIEST / SHOWSPEED RAGE MOMENT" — the R of RANKING and the
    I and S of ISHOWSPEED had gone off both edges, because the header size was a
    constant and "funniest IShowSpeed rage moments" is longer than whatever topic
    that constant was picked against.

    Eevee chooses a new topic every day and nobody sees it before it renders, so
    this cannot be fixed by picking a better constant.
    """
    from rf.editing import WIDTH, _HEADER_MAX_WIDTH_FRACTION, _render_header_to_fit

    limit = WIDTH * _HEADER_MAX_WIDTH_FRACTION
    for topic in [
        "funniest IShowSpeed rage moments",       # the one he caught
        "funniest MrBeast challenge fails",
        "funniest parkour fails",
        "the absolute funniest goalkeeper disasters of all time ever",
        "fails",
    ]:
        _png, width, _height = _render_header_to_fit(topic)
        assert width <= limit, f"{topic!r} rendered {width}px, limit {limit}px"
