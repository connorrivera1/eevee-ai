from __future__ import annotations

from pathlib import Path

from rf import assets


def test_sfx_rotation_uses_distinct_local_variants_then_stops(tmp_path, monkeypatch) -> None:
    """One stock cue may not repeat through a Top 3 by accident."""

    monkeypatch.setattr(assets, "SFX_DIR", tmp_path)
    first = tmp_path / "whoosh.wav"
    second = tmp_path / "whoosh_2.wav"
    first.write_bytes(b"placeholder")
    second.write_bytes(b"placeholder")

    used: list[Path] = []
    selected = []
    for position in range(1, 4):
        cue = assets.sfx_variant(
            "whoosh", seed="rankforge-test", position=position, used=used
        )
        selected.append(cue)
        if cue is not None:
            used.append(cue)

    assert set(selected[:2]) == {first, second}
    assert selected[2] is None
