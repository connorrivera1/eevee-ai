"""Subprocess + ffprobe helpers shared across the pipeline."""

from __future__ import annotations

import ipaddress
import json
import re
import socket
import subprocess
import sys
from functools import lru_cache
from pathlib import Path
from typing import Any, NoReturn
from urllib.parse import urlparse


@lru_cache(maxsize=512)
def _resolved_public_addresses(
    hostname: str,
    port: int,
) -> tuple[str, ...] | None:
    try:
        records = socket.getaddrinfo(
            hostname,
            port,
            type=socket.SOCK_STREAM,
        )
    except OSError:
        return None
    addresses: set[str] = set()
    for record in records:
        try:
            address = ipaddress.ip_address(record[4][0])
        except (IndexError, TypeError, ValueError):
            return None
        if (
            address.is_private
            or address.is_loopback
            or address.is_link_local
            or address.is_multicast
            or address.is_reserved
            or address.is_unspecified
        ):
            return None
        addresses.add(str(address))
    return tuple(sorted(addresses)) if addresses else None


def safe_remote_http_url(
    value: Any,
    *,
    limit: int = 4096,
    resolve_host: bool = False,
) -> str | None:
    """Return a bounded public HTTP(S) URL suitable for remote media tools.

    This rejects credentials and literal local/private network targets so a
    reviewed source manifest cannot turn yt-dlp into a localhost or metadata
    service probe.
    """
    if not isinstance(value, str) or len(value) > limit:
        return None
    candidate = value.strip()
    if not candidate or any(
        ord(character) <= 0x20 or ord(character) == 0x7F
        for character in candidate
    ):
        return None
    try:
        parsed = urlparse(candidate)
        port = parsed.port
    except (ValueError, AttributeError):
        return None
    hostname = (parsed.hostname or "").rstrip(".").casefold()
    if (
        parsed.scheme not in {"http", "https"}
        or not hostname
        or parsed.username
        or parsed.password
        or (port is None and ":" in parsed.netloc.rsplit("]", 1)[-1])
        or hostname == "localhost"
        or hostname.endswith((".localhost", ".local"))
    ):
        return None
    try:
        address = ipaddress.ip_address(hostname)
    except ValueError:
        # macOS and common HTTP stacks also accept historic IPv4 spellings
        # such as 127.1, 2130706433, and 0x7f000001. Normalize those without
        # resolving hostnames so they cannot bypass the literal-address gate.
        try:
            address = ipaddress.ip_address(socket.inet_aton(hostname))
        except OSError:
            address = None
    if address is not None and (
        address.is_private
        or address.is_loopback
        or address.is_link_local
        or address.is_multicast
        or address.is_reserved
        or address.is_unspecified
    ):
        return None
    if resolve_host and _resolved_public_addresses(
        hostname,
        port or (443 if parsed.scheme == "https" else 80),
    ) is None:
        return None
    return candidate


def log(msg: str) -> None:
    print(f"[rankforge] {msg}", flush=True)


def die(msg: str) -> NoReturn:
    print(f"[rankforge] ERROR: {msg}", file=sys.stderr, flush=True)
    raise SystemExit(1)


def run(
    cmd: list[str],
    *,
    capture: bool = False,
    check: bool = True,
    input_bytes: bytes | None = None,
    timeout: float | None = None,
) -> subprocess.CompletedProcess:
    """Run a command, surfacing stderr on failure so agents can self-correct."""
    try:
        result = subprocess.run(
            cmd,
            input=input_bytes,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE,
            check=False,
            timeout=timeout,
        )
    except FileNotFoundError:
        die(f"required tool not found: {cmd[0]} — install it "
            "(e.g. `brew install ffmpeg yt-dlp`) or set the RANKFORGE_* "
            "environment override")
    except subprocess.TimeoutExpired as error:
        # A source search must never hold the global source-history lock
        # forever.  Preserve its partial output/stderr and present the timeout
        # as a normal non-zero result so callers using ``check=False`` can
        # reject one remote candidate and continue with the next.
        stdout = error.stdout or b""
        stderr = error.stderr or b""
        if isinstance(stdout, str):
            stdout = stdout.encode("utf-8", "replace")
        if isinstance(stderr, str):
            stderr = stderr.encode("utf-8", "replace")
        limit = f"{timeout:g}" if timeout is not None else "unknown"
        detail = f"command timed out after {limit}s".encode("utf-8")
        result = subprocess.CompletedProcess(
            cmd,
            124,
            stdout=stdout,
            stderr=(stderr + b"\n" + detail).strip(),
        )
    if check and result.returncode != 0:
        stderr = (result.stderr or b"").decode("utf-8", "replace")
        # The first six arguments of an ffmpeg call are `-y -v error -ss N -t
        # N` — identical for every render, and useless for working out what
        # went wrong.
        #
        # On 2026-08-10 a render died with "Filter 'split' has output 0 (s0)
        # unconnected", which is a fault in one specific filtergraph, and the
        # log recorded `ffmpeg -y -v error -ss 1.074...`. The graph — the only
        # part that could identify the bug — was thrown away, so the failure
        # cost a publishing slot and could not be diagnosed from the record.
        #
        # So: the whole command, and the filtergraph called out separately
        # because it is what a reader actually needs.
        detail = " ".join(cmd)
        graph = ""
        for index, argument in enumerate(cmd):
            if argument in ("-filter_complex", "-vf", "-af", "-lavfi") and index + 1 < len(cmd):
                graph = f"\n{argument}:\n" + cmd[index + 1].replace(";", ";\n  ")
                break
        die(f"command failed ({result.returncode}): {detail}{graph}\n{stderr[-2000:]}")
    return result


def ffprobe_json(path: Path) -> dict:
    from .config import FFPROBE
    result = run(
        [FFPROBE, "-v", "error", "-print_format", "json",
         "-show_format", "-show_streams", str(path)],
        capture=True,
    )
    return json.loads(result.stdout.decode("utf-8", "replace"))


def media_duration(path: Path) -> float:
    info = ffprobe_json(path)
    try:
        return float(info["format"]["duration"])
    except (KeyError, ValueError):
        return 0.0


def has_audio(path: Path) -> bool:
    info = ffprobe_json(path)
    return any(s.get("codec_type") == "audio" for s in info.get("streams", []))


def slugify(text: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")
    return slug[:48] or "untitled"


def sanitize_label(text: str, limit: int = 16) -> str:
    """Drawtext-safe label: alphanumerics and spaces only, truncated."""
    clean = re.sub(r"[^A-Za-z0-9 ]+", "", text).strip()
    clean = re.sub(r"\s+", " ", clean)
    return (clean[:limit].strip() or "Clip")


def draw_escape(text: str) -> str:
    """Escape the characters drawtext treats specially."""
    out = text.replace("\\", "\\\\").replace(":", "\\:").replace("'", "\\'")
    return out.replace("%", "\\%").replace(",", "\\,")
