"""Paths and tunables for the rankforge pipeline."""

from __future__ import annotations

import os
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

PROJECTS_DIR = ROOT / "projects"
OUTBOX_DIR = ROOT / "outbox"
# Where reviewed/verified source manifests live. The autonomy worker reads this
# path from its own config (`reviewed_manifest_dir`) rather than from here, so
# this constant is only the default for tools that write manifests.
MANIFESTS_DIR = ROOT / "manifests"
DATA_DIR = ROOT / "data"
ASSETS_DIR = ROOT / "assets"
SFX_DIR = ASSETS_DIR / "sfx"
MUSIC_DIR = ASSETS_DIR / "music"
CREDENTIALS_DIR = ROOT / "credentials"

ANALYTICS_DB = DATA_DIR / "analytics.db"
CLIENT_SECRET = CREDENTIALS_DIR / "client_secret.json"
OAUTH_TOKEN = CREDENTIALS_DIR / "token.json"

def _tool(env_name: str, name: str) -> str:
    """Resolve a tool path robustly — a Finder-launched app (and therefore
    Hermes workers it spawns) may not have /opt/homebrew/bin on PATH."""
    from shutil import which
    override = os.environ.get(env_name)
    if override:
        return override
    found = which(name)
    if found:
        return found
    homebrew = Path("/opt/homebrew/bin") / name
    return str(homebrew) if homebrew.exists() else name


FFMPEG = _tool("RANKFORGE_FFMPEG", "ffmpeg")
FFPROBE = _tool("RANKFORGE_FFPROBE", "ffprobe")
YTDLP = _tool("RANKFORGE_YTDLP", "yt-dlp")

# Output canvas
WIDTH = 1080
HEIGHT = 1920
FPS = 30
BG_COLOR = "0x05070d"

# Retention format. The production requirement is now a complete one-minute
# ranking, not a 20–35 second short. Five strong beats can reach that floor
# without reviving the old 75-second padding: four 14–16 second setup/payoff
# windows plus a fast final reaction land in the 60–65 second band.
# Experiment-specific values live in ``rf.experiments``; these constants are
# the safe fallback for older/direct callers.
DEFAULT_RANKING_COUNT = 5
TARGET_TOTAL_SECONDS = 62.0
MAX_SEGMENT_SECONDS = 16.0
MIN_SEGMENT_SECONDS = 5.0
# Rank #1 is intentionally shorter than an ordinary source window. It ends on
# the reaction rather than using the one-minute requirement as an excuse for an
# outro.
MIN_FINALE_SECONDS = 2.0
FINALE_POST_PAYOFF_SECONDS = 1.0
PUNCH_ZOOM = 1.35          # hard-cut zoom factor at the detected peak
PUNCH_HOLD_SECONDS = 1.25  # how long the zoomed shot holds before cutting back
FREEZE_SECONDS = 0.35      # freeze-frame at the peak (spec requirement)
PRE_PEAK_SECONDS = 1.6     # enough context without a multi-second dead setup
POST_PEAK_MIN_SECONDS = 1.2  # keep the reaction after the moment lands

# Sourcing
SEARCH_MULTIPLIER = 36         # unique metadata probes allowed per required clip
MAX_DISCOVERY_QUERIES = 32     # bounded mix of relevance + newest-first searches
MAX_SEARCH_RESULTS_PER_QUERY = 20
MAX_DISCOVERY_CANDIDATES = 240  # was 72, and every run hit it exactly  # hard ceiling on full metadata probes per episode
# Remote media calls run while the cross-process source-history lock is held.
# These bounds let one slow YouTube request fail as a candidate instead of
# freezing every scheduled preparation behind it.
SEARCH_COMMAND_TIMEOUT_SECONDS = 15.0
METADATA_COMMAND_TIMEOUT_SECONDS = 30.0
MEDIA_DOWNLOAD_TIMEOUT_SECONDS = 120.0
MIN_SOURCE_SECONDS = 5
MAX_SOURCE_SECONDS = 14_400  # long sources are CLIPPED, not rejected — see pick_heatmap_segment
MAX_CURATED_SOURCE_SECONDS = 7_200
MAX_FILESIZE = "120M"
MAX_SOURCE_AGE_DAYS = 3_650  # a 2019 MrBeast moment is not stale, it is canon
MIN_SOURCE_VIEWS = 8_000
MIN_SOURCE_DAILY_VIEWS = 50
MIN_SOURCE_LIKE_RATIO = 0.008
MIN_CREATOR_FOLLOWERS = 25_000
MIN_BREAKOUT_SOURCE_VIEWS = 300_000
MIN_REDDIT_SCORE = 10_000
MIN_REDDIT_COMMENTS = 100
# How many clips one upload channel may contribute to an episode.
#
# One was too strict for creator episodes: every clip in "Funniest Deji
# Moments" is the same person whichever fan channel posted it, so demanding
# five distinct uploaders bought no variety and cost the episode. Nineteen
# candidates were rejected on this rule alone in one run, leaving it at 4/5 and
# publishing nothing. Two keeps an episode from becoming one channel's reupload
# reel while letting a thin creator fill its five slots.
MAX_CLIPS_PER_CHANNEL = 2
ALLOW_CHANNEL_REUSE = False

# Fonts — first existing candidate wins.
FONT_CANDIDATES = [
    "/System/Library/Fonts/Supplemental/Arial Black.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/System/Library/Fonts/Helvetica.ttc",
]

ACCENT_COLOR = "0xFF3B30"     # red accent word in titles
HILITE_COLOR = "0xFFD60A"     # current rank highlight
DIM_COLOR = "0x8E8E93"        # unrevealed list entries


def font_path() -> str:
    for cand in FONT_CANDIDATES:
        if Path(cand).exists():
            return cand
    raise RuntimeError("no usable font found; edit FONT_CANDIDATES in rf/config.py")


def ensure_dirs() -> None:
    for d in (PROJECTS_DIR, OUTBOX_DIR, DATA_DIR, SFX_DIR, MUSIC_DIR, CREDENTIALS_DIR):
        d.mkdir(parents=True, exist_ok=True)


# ---------------------------------------------------------------------------
# The ceiling on a finished episode.
#
# The finished render is measured after the real edit, not inferred from the
# planned cuts. Every new production episode must clear one minute, while the
# ceiling still prevents a weak source pool from turning into a padded reel.
MIN_EPISODE_SECONDS = 60.0
MAX_EPISODE_SECONDS = 65.0

# No creator roster, deliberately.
#
# One was added here and never wired, and it should stay unwired. Seeding
# discovery with named channels biases every episode toward the same handful of
# people, and the owner's correction was explicit: "it's not JUST funny moments
# from these youtubers, you should switch up the content too. Funny soccer
# moments, funny football moments, etc."
#
# The popularity gates already surface big creators on their own numbers,
# whoever they happen to be this week, and the most-replayed heatmap finds the
# funny moment inside whatever they published. Naming names would trade that
# for a roster somebody has to keep current.


# Publish episodes whose source clips have no machine-readable licence.
#
# YouTube does not expose one for ordinary uploads, so every scraped clip is
# "unknown" and the rights gate blocked all seven finished renders for two
# weeks. Set deliberately, on the owner's explicit and repeated instruction:
# "I will deal with any liabilities or copyright claims, but this needs to be
# done."
#
# The status of every source is still recorded in each episode's metadata.json
# — this decides whether an unverified licence BLOCKS, never whether it is
# WRITTEN DOWN. Set to False to go back to staging-only.
PUBLISH_WITH_OWNER_ASSUMED_RISK = True
