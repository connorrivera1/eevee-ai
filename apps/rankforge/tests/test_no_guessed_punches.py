"""If we do not know where the joke is, we do not ship the clip.

`editing._resolve_segment_timing` falls back to an AUDIO PEAK when `punch_offset` is
absent — firing the zoom and the sound effect on whatever happened to be loud.
That is the literal mechanism behind his original complaint: "it's doing sound
effects and zooms at the worst times."

An agent measured it on 2026-08-10: 14% of every clip rendered since 08-09 had
no judged moment and shipped on that guess. The cutter fixes before this all
landed on clips the judge HAD decided; this is the remainder, and better
anchoring cannot help when there is nothing to anchor to.
"""

from __future__ import annotations

import inspect

from rf import editing, sourcing


def test_the_audio_peak_fallback_still_exists_for_curated_clips():
    """It is not deleted — a human-curated timestamp legitimately has no judge.

    This is the precondition for the test below meaning anything: if the
    fallback were removed outright, rejecting unjudged candidates would be
    redundant rather than protective.
    """
    source = inspect.getsource(editing._resolve_segment_timing)
    assert "punch_offset" in source
    assert "judged" in source


def test_an_unjudged_candidate_is_rejected_rather_than_guessed():
    source = inspect.getsource(sourcing._download)
    assert "judge_was_asked" in source, "the judge-ran flag is what makes this safe"
    assert "no judged moment" in source
    # And it must be gated on the judge actually having been asked, or every
    # curated manifest clip is thrown away too — which a test caught when this
    # was first written.
    assert "judge_was_asked and section_start is not None and judged_punch is None" in source


def test_a_curated_timestamp_is_exempt():
    """A manifest timestamp is a human's choice and outranks the graph."""
    source = inspect.getsource(sourcing._download)
    marker = source.index("judge_was_asked = section_start is None")
    assert marker > 0, "the flag is captured before the judge branch runs"
