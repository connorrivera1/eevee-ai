"""SFX and music resolution.

Real meme sound-effects and music are copyright-sensitive, so the pipeline
never downloads them. Instead:

- assets/sfx/  — drop folder. If files named boom.*, whoosh.*, reveal.*,
  ding.* exist, they're used. Otherwise synthesized placeholders are
  generated once with ffmpeg so the pipeline always produces a complete
  video (swap in real SFX later and re-run `edit`).
- assets/music/ — optional; the first audio file found is mixed low under
  the whole Short.
"""

from __future__ import annotations

import hashlib
from pathlib import Path

from .config import FFMPEG, MUSIC_DIR, SFX_DIR
from .util import log, run

_AUDIO_EXTS = {".wav", ".mp3", ".m4a", ".aac", ".ogg", ".flac"}

# Existing meme-audio pack on this machine (see the pipeline spec's Reference
# Assets section). Used when no file was dropped into assets/sfx directly.
_OPENCLAW_AUDIO = Path.home() / ".openclaw" / "workspace" / "audio"
_PACK_ALIASES: dict[str, list[str]] = {
    "boom": ["vine_boom.mp3", "boom_808.mp3", "generated/vine_boom_synth.wav"],
    "whoosh": ["generated/whoosh.wav"],
    "reveal": ["generated/ding.wav", "oh_my_god.mp3"],
}
_PACK_MUSIC = ["generated/music_bed.wav"]

# name -> distinct ffmpeg lavfi recipes for the synthesized fallback.  The
# real drop folder still wins, but the no-assets path must not hammer the same
# canned sound three times in one 30-second video.
_PLACEHOLDERS: dict[str, tuple[str, ...]] = {
    "boom": (
        "sine=frequency=55:duration=0.7,volume=2.2,"
        "afade=t=out:st=0.15:d=0.55,lowpass=f=220",
        "sine=frequency=72:duration=0.45,volume=1.7,"
        "afade=t=out:st=0.08:d=0.37,lowpass=f=300",
        "anoisesrc=color=brown:duration=0.38:amplitude=0.75,"
        "lowpass=f=190,afade=t=out:st=0.08:d=0.30",
    ),
    "whoosh": (
        "anoisesrc=color=pink:duration=0.6:amplitude=0.55,"
        "highpass=f=300,lowpass=f=4200,afade=t=in:st=0:d=0.2,"
        "afade=t=out:st=0.35:d=0.25",
        "anoisesrc=color=white:duration=0.42:amplitude=0.35,"
        "highpass=f=650,lowpass=f=6000,afade=t=in:st=0:d=0.08,"
        "afade=t=out:st=0.18:d=0.24",
        "sine=frequency=380:duration=0.36,volume=0.42,"
        "asetrate=44100*1.45,aresample=44100,afade=t=out:st=0.10:d=0.26",
    ),
    "reveal": (
        "sine=frequency=880:duration=0.8,volume=0.8,"
        "afade=t=out:st=0.1:d=0.7",
        "sine=frequency=1046:duration=0.45,volume=0.55,"
        "afade=t=out:st=0.06:d=0.39",
    ),
}


def _find(name: str) -> list[Path]:
    """Return every intentionally named local variant in stable order."""
    if not SFX_DIR.exists():
        return []
    paths: list[Path] = []
    for path in sorted(SFX_DIR.iterdir()):
        stem = path.stem.casefold()
        if (
            path.is_file()
            and path.suffix.casefold() in _AUDIO_EXTS
            and (stem == name or stem.startswith(f"{name}_") or stem.startswith(f"{name}-"))
        ):
            paths.append(path)
    return paths


def _placeholder_variants(name: str) -> list[Path]:
    try:
        recipes = _PLACEHOLDERS[name]
    except KeyError as error:
        raise KeyError(f"unknown sfx '{name}'") from error
    SFX_DIR.mkdir(parents=True, exist_ok=True)
    variants: list[Path] = []
    for index, recipe in enumerate(recipes, start=1):
        out = SFX_DIR / f"_placeholder_{name}_{index}.wav"
        if not out.exists():
            log(
                f"synthesizing placeholder sfx '{name}' variant {index} "
                f"(drop {name}.wav or {name}_2.wav in assets/sfx to replace)"
            )
            run(
                [
                    FFMPEG,
                    "-y",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    recipe,
                    "-ar",
                    "44100",
                    "-ac",
                    "2",
                    str(out),
                ]
            )
        variants.append(out)
    return variants


def sfx_variants(name: str) -> list[Path]:
    """Resolve non-repeating sound choices, preferring the user drop folder.

    A real supplied pack is never diluted with a generated effect.  If it has
    only one matching file, callers can intentionally leave later cues silent
    rather than replay it.  The generated fallback has multiple variants so a
    clean install can still pace a Top 3 without a stock-sound loop.
    """
    local = _find(name)
    if local:
        return local
    packed = [
        _OPENCLAW_AUDIO / alias
        for alias in _PACK_ALIASES.get(name, [])
        if (_OPENCLAW_AUDIO / alias).exists()
    ]
    if packed:
        return packed
    return _placeholder_variants(name)


def sfx_variant(
    name: str,
    *,
    seed: str,
    position: int,
    used: tuple[Path, ...] | list[Path] = (),
) -> Path | None:
    """Choose one unused deterministic variant, or no cue when exhausted."""
    variants = sfx_variants(name)
    used_paths = {path.resolve() for path in used}
    available = [path for path in variants if path.resolve() not in used_paths]
    if not available:
        return None
    digest = hashlib.sha256(f"{seed}:{name}:{position}".encode()).digest()
    return available[digest[0] % len(available)]


def sfx(name: str) -> Path:
    """Return the path for a named SFX: drop-folder first, then the machine's
    meme-audio pack, then a synthesized placeholder."""
    return sfx_variants(name)[0]


def music_track() -> Path | None:
    """First user-provided music file, else the pack's music bed, else none."""
    if MUSIC_DIR.exists():
        for path in sorted(MUSIC_DIR.iterdir()):
            if path.suffix.lower() in _AUDIO_EXTS and not path.name.startswith("."):
                return path
    for alias in _PACK_MUSIC:
        cand = _OPENCLAW_AUDIO / alias
        if cand.exists():
            return cand
    return None
