#!/usr/bin/env python3
"""One-time YouTube authorization, so uploads stop depending on Buffer.

# Why this exists

Buffer was the only delivery path this pipeline had, and Buffer has no upload
endpoint at all — it pulls video from a public URL. That made a single
rate-limited third party the sole route to the owner's own channel, and on
2026-08-11 it returned `429 Retry-After: 30514` and took the channel dark for
eight and a half hours with three finished videos sitting in the outbox.

`rf/publish.py` has always had a real YouTube Data API upload path
(`_upload`). It was never usable because `credentials/token.json` did not
exist. This writes it.

After this runs, YouTube uploads never touch Buffer. TikTok still does, at four
posts a day, which is a load Buffer serves comfortably.

# What the owner has to do first (once, in his own Google account)

1. https://console.cloud.google.com → create or pick a project
2. APIs & Services → Library → enable **YouTube Data API v3**
3. APIs & Services → OAuth consent screen → External → add himself as a test user
4. APIs & Services → Credentials → Create credentials → OAuth client ID →
   **Desktop app** → download the JSON to `credentials/client_secret.json`

Then: `./authorize-youtube.py`

The browser consent step is his, always. Nothing here reads or stores a
password, and the token it writes is scoped to uploading and reading his own
channel.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLIENT_SECRET = HERE / "credentials" / "client_secret.json"
TOKEN = HERE / "credentials" / "token.json"

# Exactly the scopes rf/publish.py asks for. Keep them in step: a token minted
# with fewer scopes fails at upload time, which is the worst moment to find out.
SCOPES = [
    "https://www.googleapis.com/auth/youtube.upload",
    "https://www.googleapis.com/auth/youtube.readonly",
]


def main() -> int:
    if not CLIENT_SECRET.exists():
        print(
            "MISSING: credentials/client_secret.json\n"
            "\n"
            "That file comes from the Google Cloud Console and only you can\n"
            "create it (it is your account). Steps 1-4 at the top of this\n"
            "file, then run this again. Nothing else is needed.\n",
            file=sys.stderr,
        )
        return 2

    try:
        from google_auth_oauthlib.flow import InstalledAppFlow
        from googleapiclient.discovery import build
    except ImportError:
        print(
            "The Google client libraries are not importable by THIS python.\n"
            "Install them for the interpreter ./rankforge actually uses:\n"
            "  /opt/homebrew/bin/python3 -m pip install --user "
            "--break-system-packages google-api-python-client "
            "google-auth-oauthlib\n",
            file=sys.stderr,
        )
        return 3

    flow = InstalledAppFlow.from_client_secrets_file(str(CLIENT_SECRET), SCOPES)
    print("Opening your browser for consent — approve, then come back here.")
    creds = flow.run_local_server(port=0)

    TOKEN.parent.mkdir(parents=True, exist_ok=True)
    TOKEN.write_text(creds.to_json())
    # The token is a credential; keep it off other accounts on this machine.
    TOKEN.chmod(0o600)
    print(f"\nwrote {TOKEN}")

    # Say WHICH channel was authorized. A token for the wrong account is the
    # one failure that would otherwise be discovered by publishing to it.
    try:
        youtube = build("youtube", "v3", credentials=creds)
        response = (
            youtube.channels().list(part="snippet,statistics", mine=True).execute()
        )
        items = response.get("items") or []
        if not items:
            print(
                "\nWARNING: the token works but no channel came back. If this\n"
                "Google account has no YouTube channel, uploads will fail.",
                file=sys.stderr,
            )
            return 1
        channel = items[0]
        title = channel["snippet"]["title"]
        subs = channel.get("statistics", {}).get("subscriberCount", "?")
        print(f"\nAUTHORIZED CHANNEL: {title}  ({subs} subscribers)")
        print(f"channel id: {channel['id']}")
        print(
            "\nIf that is not the channel the videos belong on, delete\n"
            "credentials/token.json and run this again in a browser profile\n"
            "signed into the right account."
        )
    except Exception as error:  # noqa: BLE001 - identity check is advisory
        print(f"\ntoken written, but the identity check failed: {error}")
        return 1

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
