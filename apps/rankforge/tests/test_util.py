from __future__ import annotations

import sys
import subprocess
from pathlib import Path
from unittest import mock

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import util
from rf.util import safe_remote_http_url


def test_remote_url_resolution_fails_closed_for_private_dns_targets() -> None:
    with mock.patch(
        "rf.util._resolved_public_addresses",
        return_value=None,
    ):
        assert (
            safe_remote_http_url(
                "https://127.0.0.1.nip.io/video.mp4",
                resolve_host=True,
            )
            is None
        )


def test_remote_url_resolution_accepts_only_confirmed_public_targets() -> None:
    with mock.patch(
        "rf.util._resolved_public_addresses",
        return_value=("203.0.113.10",),
    ):
        assert (
            safe_remote_http_url(
                "https://media.example/video.mp4",
                resolve_host=True,
            )
            == "https://media.example/video.mp4"
        )


def test_run_returns_a_recoverable_result_when_a_remote_command_times_out() -> None:
    """Source callers use check=False so one slow YouTube call cannot own a slot."""
    with mock.patch(
        "rf.util.subprocess.run",
        side_effect=subprocess.TimeoutExpired(
            ["yt-dlp", "ytsearch20:coryxkenshin"],
            15,
            output=b"partial result",
            stderr=b"network still waiting",
        ),
    ):
        result = util.run(
            ["yt-dlp", "ytsearch20:coryxkenshin"],
            capture=True,
            check=False,
            timeout=15,
        )

    assert result.returncode == 124
    assert result.stdout == b"partial result"
    assert b"network still waiting" in result.stderr
    assert b"timed out after 15s" in result.stderr
