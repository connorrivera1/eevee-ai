"""Fail-closed Buffer MCP publishing adapter.

Buffer's current API does not accept file uploads. Video posts reference a
stable, public HTTPS URL, so this adapter hashes both the local render and the
currently hosted bytes before it asks Buffer to schedule anything:

https://developers.buffer.com/guides/integrations/mcp.html/
https://developers.buffer.com/guides/hosting-media.html

No Buffer tool name or argument shape is hardcoded. The adapter initializes an
MCP session, paginates ``tools/list``, selects compatible tools from their live
JSON Schemas, verifies the configured organization/channels, and calls the
exact discovered tool name. A call is only reported as successful when MCP did
not mark it as an error and the result contains a structured remote post ID.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from enum import Enum
from pathlib import Path
from typing import Any, Protocol
from urllib.error import HTTPError, URLError
from urllib.parse import parse_qsl, urlparse
from urllib.request import HTTPRedirectHandler, Request, build_opener

from .buffer_gate import (
    BudgetedTransport,
    BufferBudget,
    verification_fingerprint,
)
from .publish import owner_assumed_risk
from .util import safe_remote_http_url

DEFAULT_BUFFER_MCP_URL = "https://mcp.buffer.com/mcp"
# The key he actually stored is under the retired identity, and renaming the
# constant during the folder consolidation would have silently killed
# publishing on the next slot — the Keychain does not rename with the app.
DEFAULT_BUFFER_KEYCHAIN_SERVICE = "com.friday.desktop.buffer-api-key"
DEFAULT_BUFFER_KEYCHAIN_ACCOUNT = "connorrivera"
MCP_PROTOCOL_VERSION = "2025-06-18"
_CLIENT_INFO = {"name": "friday-rankforge", "version": "1.0.0"}
_SHA256 = re.compile(r"^[a-f0-9]{64}$")
_PUBLISHABLE_RIGHTS = frozenset(
    {"creator_permission", "creative_commons", "licensed"}
)
_DISCONNECTED_STATUSES = frozenset(
    {"disconnected", "disabled", "expired", "failed", "inactive", "revoked"}
)
_EXPIRING_QUERY_KEYS = frozenset(
    {
        "expires",
        "signature",
        "token",
        "x-amz-expires",
        "x-amz-signature",
        "x-goog-expires",
        "x-goog-signature",
    }
)
_BUFFER_MCP_HOST = "mcp.buffer.com"
_BUFFER_MCP_PATH = "/mcp"
_POST_LIST_PAGE_SIZE = 100
_POST_LIST_MAX_PAGES = 10
_POST_LIST_MAX_RECORDS = 1_000


class BufferMcpError(RuntimeError):
    """Base class for a Buffer MCP refusal or failure."""


class BufferMcpConfigurationError(BufferMcpError):
    """Required server, credential, account, or channel config is absent."""


class BufferMcpProtocolError(BufferMcpError):
    """The remote endpoint did not honor the MCP contract."""


class BufferMcpReadinessError(BufferMcpError):
    """The discovered tools or connected destinations are insufficient."""


class BufferMcpPublishError(BufferMcpError):
    """A publish request or remote tool result failed closed."""


class McpTransport(Protocol):
    """Small injectable boundary used by the adapter and its tests."""

    def request(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> Mapping[str, Any]:
        ...

    def notify(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> None:
        ...


MediaVerifier = Callable[[str, str, int], None]


@dataclass(frozen=True)
class BufferMcpConfig:
    """Explicit Buffer connection and destination allow-list."""

    server_url: str
    api_key: str = field(repr=False)
    account_id: str
    channel_ids: tuple[str, ...]

    @classmethod
    def from_env(cls) -> BufferMcpConfig:
        """Load strict config, using Friday's Keychain item as a secret fallback."""
        raw_channels = os.environ.get("BUFFER_CHANNEL_IDS", "")
        channels: Sequence[Any]
        if raw_channels.lstrip().startswith("["):
            try:
                parsed = json.loads(raw_channels)
            except json.JSONDecodeError as error:
                raise BufferMcpConfigurationError(
                    f"BUFFER_CHANNEL_IDS is invalid JSON: {error}"
                ) from error
            if not isinstance(parsed, list):
                raise BufferMcpConfigurationError(
                    "BUFFER_CHANNEL_IDS JSON must be an array"
                )
            channels = parsed
        else:
            channels = raw_channels.split(",")
        api_key = os.environ.get("BUFFER_API_KEY", "").strip()
        if not api_key:
            api_key = _read_keychain_secret(
                os.environ.get(
                    "BUFFER_KEYCHAIN_SERVICE",
                    DEFAULT_BUFFER_KEYCHAIN_SERVICE,
                ),
                os.environ.get(
                    "BUFFER_KEYCHAIN_ACCOUNT",
                    DEFAULT_BUFFER_KEYCHAIN_ACCOUNT,
                ),
            )
        return cls(
            server_url=os.environ.get(
                "BUFFER_MCP_URL", DEFAULT_BUFFER_MCP_URL
            ),
            api_key=api_key,
            account_id=(
                os.environ.get("BUFFER_ORGANIZATION_ID")
                or os.environ.get("BUFFER_ACCOUNT_ID", "")
            ),
            channel_ids=tuple(str(value).strip() for value in channels),
        )

    def validate(self) -> None:
        if not isinstance(self.server_url, str) or not self.server_url.strip():
            raise BufferMcpConfigurationError(
                "Buffer MCP server URL is not configured"
            )
        server_url = safe_remote_http_url(self.server_url)
        parsed_server = urlparse(server_url or "")
        if (
            server_url is None
            or parsed_server.scheme != "https"
            or parsed_server.hostname != _BUFFER_MCP_HOST
            or parsed_server.port not in (None, 443)
            or parsed_server.path != _BUFFER_MCP_PATH
            or parsed_server.params
            or parsed_server.query
            or parsed_server.fragment
            or parsed_server.username
            or parsed_server.password
        ):
            raise BufferMcpConfigurationError(
                "Buffer MCP server must be the pinned official "
                f"https://{_BUFFER_MCP_HOST}{_BUFFER_MCP_PATH} endpoint"
            )
        if not isinstance(self.api_key, str) or not self.api_key.strip():
            raise BufferMcpConfigurationError(
                "Buffer API credential is not configured"
            )
        if not _safe_identifier(self.account_id):
            raise BufferMcpConfigurationError(
                "Buffer account/organization ID is not configured"
            )
        channel_ids = tuple(
            value for value in self.channel_ids if _safe_identifier(value)
        )
        if not channel_ids:
            raise BufferMcpConfigurationError(
                "no Buffer destination channels are configured"
            )
        if len(channel_ids) != len(self.channel_ids):
            raise BufferMcpConfigurationError(
                "Buffer destination channel IDs must be non-empty strings"
            )
        if len(set(channel_ids)) != len(channel_ids):
            raise BufferMcpConfigurationError(
                "Buffer destination channel IDs contain duplicates"
            )


@dataclass(frozen=True)
class BufferPostRequest:
    """One authorized, content-addressed post for one allow-listed channel."""

    media_file: Path
    hosted_media_url: str
    expected_sha256: str
    caption: str
    channel_id: str
    scheduled_for: datetime
    authorization_id: str
    source_rights: tuple[str, ...]
    # YouTube refuses a post without both of these, and the scheduled path had
    # neither: `BufferPostRequest` carried no title at all, so every automatic
    # slot that finally reached Buffer came back
    # "Invalid post: YouTube posts require a title., YouTube posts require a
    # category." The manual `rankforge deliver` path has always sent them
    # (deliver.py:508-514); this one could not, and that asymmetry is what kept
    # the channel empty after the rights and approval gates were opened.
    #
    # Defaulted so every existing caller and test keeps working; the worker
    # passes the real episode title.
    title: str = ""


@dataclass(frozen=True)
class BufferReadiness:
    account_id: str
    connected_channel_ids: tuple[str, ...]
    account_tool: str
    channel_tool: str
    post_list_tool: str
    publish_tool: str


@dataclass(frozen=True)
class BufferScheduledPost:
    """One Buffer post whose due time can constrain channel cadence."""

    remote_post_id: str
    channel_id: str
    due_at: datetime
    status: str


@dataclass(frozen=True)
class BufferPostReceipt:
    remote_post_id: str
    tool_name: str
    account_id: str
    channel_id: str
    scheduled_for: str
    media_file: str
    hosted_media_url: str
    media_sha256: str
    caption_sha256: str
    authorization_id: str


@dataclass(frozen=True)
class _Tool:
    name: str
    description: str
    input_schema: Mapping[str, Any]
    output_schema: Mapping[str, Any] | None
    annotations: Mapping[str, Any]


@dataclass(frozen=True)
class _Slot:
    path: tuple[str, ...]
    schema: Mapping[str, Any]

    @property
    def name(self) -> str:
        return self.path[-1]


class StreamableHttpMcpTransport:
    """Minimal synchronous MCP Streamable HTTP client for Buffer."""

    def __init__(
        self, server_url: str, api_key: str, *, timeout_seconds: float = 30.0
    ) -> None:
        self.server_url = server_url
        self.api_key = api_key
        self.timeout_seconds = timeout_seconds
        self._next_id = 0
        self._session_id: str | None = None
        self._protocol_version = MCP_PROTOCOL_VERSION
        self._opener = build_opener(_NoRedirectHandler())

    def request(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> Mapping[str, Any]:
        self._next_id += 1
        request_id = self._next_id
        payload: dict[str, Any] = {
            "jsonrpc": "2.0",
            "id": request_id,
            "method": method,
        }
        if params is not None:
            payload["params"] = dict(params)
        body, headers = self._post(payload)
        if method == "initialize":
            session_id = headers.get("Mcp-Session-Id")
            if session_id:
                self._session_id = session_id
        response = _decode_mcp_http_body(body, headers, request_id)
        if response.get("jsonrpc") != "2.0" or response.get("id") != request_id:
            raise BufferMcpProtocolError(
                "Buffer MCP returned a mismatched JSON-RPC response"
            )
        error = response.get("error")
        if isinstance(error, Mapping):
            message = str(error.get("message") or "unknown protocol error")
            raise BufferMcpProtocolError(f"Buffer MCP error: {message}")
        result = response.get("result")
        if not isinstance(result, Mapping):
            raise BufferMcpProtocolError(
                "Buffer MCP response is missing an object result"
            )
        if method == "initialize":
            negotiated = result.get("protocolVersion")
            if isinstance(negotiated, str) and negotiated:
                self._protocol_version = negotiated
        return result

    def notify(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> None:
        payload: dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            payload["params"] = dict(params)
        self._post(payload, notification=True)

    def _post(
        self, payload: Mapping[str, Any], *, notification: bool = False
    ) -> tuple[bytes, Mapping[str, str]]:
        headers = {
            "Accept": "application/json, text/event-stream",
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "MCP-Protocol-Version": self._protocol_version,
            "User-Agent": "Friday-RankForge/1.0",
        }
        if self._session_id:
            headers["Mcp-Session-Id"] = self._session_id
        request = Request(
            self.server_url,
            data=json.dumps(payload, separators=(",", ":")).encode("utf-8"),
            headers=headers,
            method="POST",
        )
        try:
            with self._opener.open(
                request, timeout=self.timeout_seconds
            ) as response:
                body = response.read()
                response_headers = dict(response.headers.items())
                status = response.status
        except HTTPError as error:
            if error.code in {401, 403}:
                raise BufferMcpConfigurationError(
                    "Buffer MCP rejected the configured credential"
                ) from error
            detail = error.read(500).decode("utf-8", "replace").strip()
            raise BufferMcpProtocolError(
                f"Buffer MCP HTTP {error.code}: {detail or error.reason}"
            ) from error
        except (OSError, URLError) as error:
            raise BufferMcpProtocolError(
                f"Buffer MCP connection failed: {error}"
            ) from error
        if notification and status in {200, 202, 204}:
            return body, response_headers
        if status != 200:
            raise BufferMcpProtocolError(
                f"Buffer MCP returned unexpected HTTP {status}"
            )
        return body, response_headers


class _NoRedirectHandler(HTTPRedirectHandler):
    """Never forward Friday's Buffer bearer credential across redirects."""

    def redirect_request(
        self,
        req: Request,
        fp: Any,
        code: int,
        msg: str,
        headers: Mapping[str, str],
        newurl: str,
    ) -> None:
        return None


class BufferMcpAdapter:
    """Discover, verify, and call Buffer tools without name assumptions."""

    def __init__(
        self,
        config: BufferMcpConfig,
        *,
        transport: McpTransport | None = None,
        media_verifier: MediaVerifier | None = None,
        budget: BufferBudget | None = None,
    ) -> None:
        config.validate()
        self.config = config
        base_transport = transport or StreamableHttpMcpTransport(
            config.server_url, config.api_key
        )
        # Wrapped at the transport, not around `connect()`, because
        # `scheduled_posts` and `schedule_video` re-connect from the inside
        # whenever their tool handles are unset — a guard around `connect()`
        # would not see those calls at all.
        self.budget = budget
        self.transport: McpTransport = (
            BudgetedTransport(base_transport, budget)
            if budget is not None
            else base_transport
        )
        self._verification_fingerprint = verification_fingerprint(
            config.account_id, config.channel_ids
        )
        self.media_verifier = media_verifier or _verify_hosted_media
        self._account_tool: _Tool | None = None
        self._channel_tool: _Tool | None = None
        self._post_list_tool: _Tool | None = None
        self._publish_tool: _Tool | None = None
        self._connected_channels: tuple[str, ...] = ()
        # channel id -> the service Buffer says it posts to ("youtube",
        # "tiktok", ...). Learned from the same channel lookup that already
        # proves the channels are connected, because the per-service post
        # metadata is only valid for the service it names.
        self._channel_services: dict[str, str] = {}

    def connect(self) -> BufferReadiness:
        initialized = self.transport.request(
            "initialize",
            {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": _CLIENT_INFO,
            },
        )
        protocol = initialized.get("protocolVersion")
        capabilities = initialized.get("capabilities")
        if not isinstance(protocol, str) or not protocol:
            raise BufferMcpProtocolError(
                "Buffer MCP initialize result omitted protocolVersion"
            )
        if not isinstance(capabilities, Mapping) or not isinstance(
            capabilities.get("tools"), Mapping
        ):
            raise BufferMcpReadinessError(
                "Buffer MCP server did not advertise tool support"
            )
        self.transport.notify("notifications/initialized")

        tools = self._list_tools()
        self._account_tool = _select_account_tool(tools)
        self._channel_tool = _select_channel_tool(tools, self.config.account_id)
        self._post_list_tool = _select_post_list_tool(
            tools,
            self.config.account_id,
            self.config.channel_ids,
        )
        self._publish_tool = _select_publish_tool(tools)
        cached = (
            self.budget.cached_verification(self._verification_fingerprint)
            if self.budget is not None
            else None
        )
        if cached is not None:
            # This exact organization and ordered channel allow-list was proven
            # against Buffer within the TTL. Re-proving it costs two more tool
            # calls, one of them the account lookup Buffer actually rate-limits
            # — and spending that budget 96 times a day is what took the
            # channel down for eight hours at a stretch. The proof is still
            # required; it is just not required *again* every fifteen minutes.
            self._connected_channels = cached["connected_channel_ids"]
            self._channel_services = dict(cached["channel_services"])
        else:
            self._verify_account(self._account_tool)
            self._connected_channels = self._verify_channels(self._channel_tool)
            if self.budget is not None:
                self.budget.store_verification(
                    self._verification_fingerprint,
                    connected_channel_ids=self._connected_channels,
                    channel_services=self._channel_services,
                )
        return BufferReadiness(
            account_id=self.config.account_id,
            connected_channel_ids=self._connected_channels,
            account_tool=self._account_tool.name,
            channel_tool=self._channel_tool.name,
            post_list_tool=self._post_list_tool.name,
            publish_tool=self._publish_tool.name,
        )

    def channel_services(self) -> dict[str, str]:
        """Which network each verified channel posts to, keyed by channel ID.

        Learned by `_verify_channels` during `connect()`, so before a connect
        this is honestly empty rather than guessed. The delivery reconciler
        needs it to turn Buffer's failure-notice wording — which names a
        service, never a channel ID — back into the exact journaled channel.
        """
        return {
            channel_id: service.strip().casefold()
            for channel_id, service in self._channel_services.items()
            if service.strip()
        }

    def scheduled_posts(
        self,
        *,
        channel_ids: Sequence[str],
        due_at_start: datetime,
        due_at_end: datetime,
    ) -> tuple[BufferScheduledPost, ...]:
        """Read Buffer's post ledger without mutating its queue.

        The caller uses this as a cadence boundary, so an unknown response is
        not an empty schedule.  Tool discovery, account binding, response
        shape, post fields, and pagination all fail closed.
        """

        if self._post_list_tool is None:
            self.connect()
        assert self._post_list_tool is not None
        targets = tuple(channel_ids)
        if not targets or any(
            channel not in self.config.channel_ids for channel in targets
        ):
            raise BufferMcpReadinessError(
                "Buffer post lookup channels exceed the configured allow-list"
            )
        _validate_post_window(due_at_start, due_at_end)

        found: dict[str, BufferScheduledPost] = {}
        seen_cursors: set[str] = set()
        cursor: str | None = None
        record_count = 0
        for page_number in range(1, _POST_LIST_MAX_PAGES + 1):
            arguments = _build_post_list_arguments(
                self._post_list_tool.input_schema,
                self.config.account_id,
                channel_ids=targets,
                due_at_start=due_at_start,
                due_at_end=due_at_end,
                after=cursor,
            )
            result = self.transport.request(
                "tools/call",
                {"name": self._post_list_tool.name, "arguments": arguments},
            )
            payloads = _successful_tool_payloads(
                result, "Buffer scheduled-post lookup"
            )
            page_posts, page_records = _extract_scheduled_post_page(payloads)
            record_count += page_records
            if record_count > _POST_LIST_MAX_RECORDS:
                raise BufferMcpProtocolError(
                    "Buffer scheduled-post lookup exceeded its record cap"
                )
            for post in page_posts:
                if post.channel_id not in targets:
                    raise BufferMcpProtocolError(
                        "Buffer scheduled-post lookup ignored its channel filter"
                    )
                if not (due_at_start <= post.due_at <= due_at_end):
                    raise BufferMcpProtocolError(
                        "Buffer scheduled-post lookup ignored its dueAt filter"
                    )
                prior = found.get(post.remote_post_id)
                if prior is not None and prior != post:
                    raise BufferMcpProtocolError(
                        "Buffer returned conflicting records across post-list pages"
                    )
                found[post.remote_post_id] = post

            page_outcome = _post_page_outcome(payloads)
            if page_outcome.kind is _PostPageKind.TERMINAL:
                return tuple(
                    sorted(
                        found.values(),
                        key=lambda post: (post.due_at, post.remote_post_id),
                    )
                )
            if page_outcome.kind is _PostPageKind.AMBIGUOUS:
                raise BufferMcpProtocolError(
                    "Buffer scheduled-post lookup omitted explicit terminal "
                    "pagination proof"
                )
            next_cursor = page_outcome.cursor
            if next_cursor is None:
                raise BufferMcpProtocolError(
                    "Buffer scheduled-post lookup omitted its next cursor"
                )
            if next_cursor in seen_cursors:
                raise BufferMcpProtocolError(
                    "Buffer scheduled-post lookup repeated a pagination cursor"
                )
            seen_cursors.add(next_cursor)
            cursor = next_cursor
            if page_number == _POST_LIST_MAX_PAGES:
                raise BufferMcpProtocolError(
                    "Buffer scheduled-post lookup exceeded its page cap"
                )

        raise BufferMcpProtocolError(
            "Buffer scheduled-post lookup did not reach a final page"
        )

    def schedule_video(self, request: BufferPostRequest) -> BufferPostReceipt:
        if self._publish_tool is None or not self._connected_channels:
            self.connect()
        assert self._publish_tool is not None
        self._validate_request(request)

        media_path = request.media_file.expanduser().resolve()
        media_size = media_path.stat().st_size
        media_sha256 = _sha256(media_path)
        expected_sha256 = request.expected_sha256.strip().lower()
        if not _constant_time_equal(media_sha256, expected_sha256):
            raise BufferMcpPublishError(
                "local media hash does not match the authorized SHA-256"
            )
        self.media_verifier(
            request.hosted_media_url, expected_sha256, media_size
        )

        arguments = _build_publish_arguments(
            self._publish_tool.input_schema,
            caption=request.caption,
            channel_id=request.channel_id,
            account_id=self.config.account_id,
            scheduled_for=_iso_utc(request.scheduled_for),
            media_url=request.hosted_media_url,
            media_sha256=expected_sha256,
            title=request.title,
            service=self._channel_services.get(request.channel_id, ""),
        )
        caption_sha256 = hashlib.sha256(
            request.caption.encode("utf-8")
        ).hexdigest()
        binding = {
            "authorizationId": request.authorization_id,
            "accountId": self.config.account_id,
            "channelId": request.channel_id,
            "scheduledFor": _iso_utc(request.scheduled_for),
            "mediaFile": str(media_path),
            "mediaUrl": request.hosted_media_url,
            "mediaSha256": expected_sha256,
            "captionSha256": caption_sha256,
        }
        result = self.transport.request(
            "tools/call",
            {
                "name": self._publish_tool.name,
                "arguments": arguments,
                "_meta": {
                    "com.friday.rankforge/buffer-binding": binding,
                },
            },
        )
        payloads = _successful_tool_payloads(result, "Buffer publish")
        remote_post_id = _extract_remote_post_id(
            payloads,
            expected_channel_id=request.channel_id,
            expected_scheduled_for=_iso_utc(request.scheduled_for),
        )
        if not remote_post_id:
            raise BufferMcpPublishError(
                "Buffer tool did not return a structured remote post ID"
                + _post_id_diagnostic(payloads)
            )
        if remote_post_id in {
            request.channel_id,
            self.config.account_id,
            expected_sha256,
            request.authorization_id,
        }:
            raise BufferMcpPublishError(
                "Buffer tool returned an identifier that is not a post ID"
            )
        return BufferPostReceipt(
            remote_post_id=remote_post_id,
            tool_name=self._publish_tool.name,
            account_id=self.config.account_id,
            channel_id=request.channel_id,
            scheduled_for=_iso_utc(request.scheduled_for),
            media_file=str(media_path),
            hosted_media_url=request.hosted_media_url,
            media_sha256=expected_sha256,
            caption_sha256=caption_sha256,
            authorization_id=request.authorization_id,
        )

    def _list_tools(self) -> list[_Tool]:
        tools: list[_Tool] = []
        cursor: str | None = None
        seen_cursors: set[str] = set()
        for _page in range(50):
            params = {"cursor": cursor} if cursor else {}
            result = self.transport.request("tools/list", params)
            raw_tools = result.get("tools")
            if not isinstance(raw_tools, list):
                raise BufferMcpProtocolError(
                    "Buffer MCP tools/list result omitted tools"
                )
            for raw in raw_tools:
                tools.append(_parse_tool(raw))
            next_cursor = result.get("nextCursor")
            if next_cursor is None:
                break
            if not isinstance(next_cursor, str) or not next_cursor:
                raise BufferMcpProtocolError(
                    "Buffer MCP tools/list returned an invalid cursor"
                )
            if next_cursor in seen_cursors:
                raise BufferMcpProtocolError(
                    "Buffer MCP tools/list repeated a pagination cursor"
                )
            seen_cursors.add(next_cursor)
            cursor = next_cursor
        else:
            raise BufferMcpProtocolError(
                "Buffer MCP tools/list exceeded 50 pages"
            )
        if not tools:
            raise BufferMcpReadinessError(
                "Buffer MCP server exposed no tools"
            )
        return tools

    def _verify_account(self, tool: _Tool) -> None:
        arguments: dict[str, Any] = {}
        _fill_schema_constants(tool.input_schema, arguments)
        missing = _missing_required(tool.input_schema, arguments)
        if missing:
            raise BufferMcpReadinessError(
                "Buffer account lookup requires unsupported arguments: "
                + ", ".join(missing)
            )
        result = self.transport.request(
            "tools/call", {"name": tool.name, "arguments": arguments}
        )
        payloads = _successful_tool_payloads(
            result, "Buffer account lookup"
        )
        account_ids = _extract_account_ids(payloads)
        if self.config.account_id not in account_ids:
            raise BufferMcpReadinessError(
                "configured Buffer account/organization is not authenticated"
            )

    def _verify_channels(self, tool: _Tool) -> tuple[str, ...]:
        arguments, account_bound = _build_channel_arguments(
            tool.input_schema, self.config.account_id
        )
        result = self.transport.request(
            "tools/call", {"name": tool.name, "arguments": arguments}
        )
        payloads = _successful_tool_payloads(result, "Buffer channel lookup")
        account_ids = _extract_account_ids(payloads)
        if account_ids and self.config.account_id not in account_ids:
            raise BufferMcpReadinessError(
                "configured Buffer account was not returned by the server"
            )
        if not account_bound and self.config.account_id not in account_ids:
            raise BufferMcpReadinessError(
                "Buffer channel lookup could not verify the configured account"
            )

        records = _extract_channel_records(payloads)
        connected: set[str] = set()
        services: dict[str, str] = {}
        for record in records:
            channel_id = _channel_id(record)
            if not channel_id or _record_is_disconnected(record):
                continue
            record_accounts = _record_account_ids(record)
            if (
                record_accounts
                and self.config.account_id not in record_accounts
            ):
                continue
            connected.add(channel_id)
            service = _record_service(record)
            if service:
                services[channel_id] = service
        self._channel_services = services
        missing = [
            channel_id
            for channel_id in self.config.channel_ids
            if channel_id not in connected
        ]
        if missing:
            raise BufferMcpReadinessError(
                "configured Buffer channels are absent or disconnected: "
                + ", ".join(missing)
            )
        return tuple(
            channel_id
            for channel_id in self.config.channel_ids
            if channel_id in connected
        )

    def _validate_request(self, request: BufferPostRequest) -> None:
        if request.channel_id not in self.config.channel_ids:
            raise BufferMcpPublishError(
                "post destination is not in the configured Buffer channel set"
            )
        if request.channel_id not in self._connected_channels:
            raise BufferMcpPublishError(
                "post destination is not a verified connected Buffer channel"
            )
        if not isinstance(request.media_file, Path):
            raise BufferMcpPublishError("media_file must be a pathlib.Path")
        media_path = request.media_file.expanduser().resolve()
        if not media_path.is_file() or media_path.stat().st_size <= 0:
            raise BufferMcpPublishError(
                "authorized local media file is missing or empty"
            )
        expected_sha256 = request.expected_sha256.strip().lower()
        if not _SHA256.fullmatch(expected_sha256):
            raise BufferMcpPublishError(
                "expected media SHA-256 must contain exactly 64 hex characters"
            )
        if not isinstance(request.caption, str) or not request.caption.strip():
            raise BufferMcpPublishError("Buffer caption is empty")
        if len(request.caption) > 5000 or any(
            ord(character) == 0 for character in request.caption
        ):
            raise BufferMcpPublishError("Buffer caption is invalid or too long")
        if not _safe_identifier(request.authorization_id):
            raise BufferMcpPublishError(
                "a concrete Buffer authorization ID is required"
            )
        rights = tuple(_normalise_rights(value) for value in request.source_rights)
        if not rights:
            raise BufferMcpPublishError(
                "source rights are missing for the Buffer post"
            )
        # The last rights gate, and it honours the same switch as the first.
        #
        # `publish._rights_blockers` grew `and not owner_assumed_risk()` when
        # the owner took the copyright exposure onto himself. This one did not,
        # so a draft could clear every earlier check and still be refused here
        # with "blocked by source rights: private_review_only" — the switch on,
        # the render valid, and the post refused by the adapter that actually
        # talks to Buffer.
        #
        # His instruction, given four times, the last time as: "This 'rights
        # review' thing has got to go, it keeps stopping the agents from
        # publishing a video [...] You're not going to get copyrighted by
        # clipping popular streamers and ranking them. In fact, they encourage
        # it." Earlier, and recorded at `publish.owner_assumed_risk`: "I will
        # deal with any liabilities or copyright claims, but this needs to be
        # done."
        #
        # What is NOT waived, here or upstream: the clip must still name its
        # source and carry a real source URL — `publish._rights_blockers` keeps
        # `missing_source_url` unwaivable — so the record of which clip came
        # from which creator survives intact. That record is what answers a
        # claim if one ever arrives. The switch decides whether to post; it
        # does not decide whether to keep the receipt.
        blockers = [
            value for value in rights if value not in _PUBLISHABLE_RIGHTS
        ]
        if blockers and not owner_assumed_risk():
            raise BufferMcpPublishError(
                "Buffer post is blocked by source rights: "
                + ", ".join(sorted(set(blockers)))
            )
        if request.scheduled_for.tzinfo is None:
            raise BufferMcpPublishError(
                "Buffer schedule must include an explicit timezone"
            )
        now = datetime.now(timezone.utc)
        scheduled = request.scheduled_for.astimezone(timezone.utc)
        if scheduled <= now:
            raise BufferMcpPublishError(
                "Buffer schedule must be in the future"
            )
        if (scheduled - now).days > 366:
            raise BufferMcpPublishError(
                "Buffer schedule is more than one year in the future"
            )
        _validate_hosted_media_url(request.hosted_media_url)


def _safe_identifier(value: object) -> bool:
    return (
        isinstance(value, str)
        and bool(value.strip())
        and len(value) <= 512
        and all(character.isprintable() for character in value)
    )


def _read_keychain_secret(service: str, account: str) -> str:
    """Read one macOS Keychain secret without ever echoing it."""
    if not service.strip() or not account.strip():
        return ""
    try:
        result = subprocess.run(
            [
                "/usr/bin/security",
                "find-generic-password",
                "-s",
                service,
                "-a",
                account,
                "-w",
            ],
            check=False,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=5,
        )
    except (OSError, subprocess.SubprocessError):
        return ""
    if result.returncode != 0:
        return ""
    return result.stdout.strip()


def _normalise_key(value: object) -> str:
    return re.sub(r"[^a-z0-9]+", "", str(value).casefold())


def _normalise_rights(value: object) -> str:
    normalised = re.sub(r"[\s-]+", "_", str(value or "").strip().lower())
    aliases = {
        "cc": "creative_commons",
        "cc_by": "creative_commons",
        "permission": "creator_permission",
        "permission_granted": "creator_permission",
    }
    return aliases.get(normalised, normalised)


def _constant_time_equal(left: str, right: str) -> bool:
    import hmac

    return hmac.compare_digest(left, right)


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _iso_utc(value: datetime) -> str:
    return value.astimezone(timezone.utc).isoformat().replace("+00:00", "Z")


def _validate_hosted_media_url(
    value: str,
    *,
    resolve_host: bool = False,
) -> str:
    safe_url = safe_remote_http_url(value, resolve_host=resolve_host)
    if safe_url is None or urlparse(safe_url).scheme != "https":
        raise BufferMcpPublishError(
            "Buffer video requires a public HTTPS media URL"
        )
    query_keys = {
        key.casefold() for key, _value in parse_qsl(urlparse(safe_url).query)
    }
    if query_keys & _EXPIRING_QUERY_KEYS:
        raise BufferMcpPublishError(
            "Buffer media URL appears signed or expiring; use a stable URL"
        )
    return safe_url


def _verify_hosted_media(
    media_url: str, expected_sha256: str, expected_size: int
) -> None:
    """Verify that Buffer's public locator currently serves the exact render."""
    _validate_hosted_media_url(media_url, resolve_host=True)
    request = Request(
        media_url,
        headers={
            "Accept": "video/*, application/octet-stream",
            "User-Agent": "Friday-RankForge-MediaVerifier/1.0",
        },
        method="GET",
    )
    digest = hashlib.sha256()
    total = 0
    try:
        with build_opener(_NoRedirectHandler()).open(
            request, timeout=45
        ) as response:
            final_url = response.geturl()
            _validate_hosted_media_url(final_url, resolve_host=True)
            content_length = response.headers.get("Content-Length")
            if content_length:
                try:
                    declared = int(content_length)
                except ValueError as error:
                    raise BufferMcpPublishError(
                        "hosted media returned an invalid Content-Length"
                    ) from error
                if declared != expected_size:
                    raise BufferMcpPublishError(
                        "hosted media size differs from the local render"
                    )
            while True:
                chunk = response.read(min(1024 * 1024, expected_size + 1 - total))
                if not chunk:
                    break
                total += len(chunk)
                if total > expected_size:
                    raise BufferMcpPublishError(
                        "hosted media is larger than the local render"
                    )
                digest.update(chunk)
    except BufferMcpError:
        raise
    except (HTTPError, URLError, OSError) as error:
        raise BufferMcpPublishError(
            f"hosted Buffer media could not be verified: {error}"
        ) from error
    if total != expected_size:
        raise BufferMcpPublishError(
            "hosted media size differs from the local render"
        )
    if not _constant_time_equal(digest.hexdigest(), expected_sha256):
        raise BufferMcpPublishError(
            "hosted media hash differs from the authorized render"
        )


def _decode_mcp_http_body(
    body: bytes, headers: Mapping[str, str], request_id: int
) -> Mapping[str, Any]:
    content_type = ""
    for key, value in headers.items():
        if key.casefold() == "content-type":
            content_type = value.casefold()
            break
    messages: list[Any] = []
    if "text/event-stream" in content_type:
        event_data: list[str] = []
        for raw_line in body.decode("utf-8", "replace").splitlines():
            if raw_line.startswith("data:"):
                event_data.append(raw_line[5:].lstrip())
            elif not raw_line and event_data:
                try:
                    messages.append(json.loads("\n".join(event_data)))
                except json.JSONDecodeError as error:
                    raise BufferMcpProtocolError(
                        f"Buffer MCP returned invalid SSE JSON: {error}"
                    ) from error
                event_data = []
        if event_data:
            try:
                messages.append(json.loads("\n".join(event_data)))
            except json.JSONDecodeError as error:
                raise BufferMcpProtocolError(
                    f"Buffer MCP returned invalid SSE JSON: {error}"
                ) from error
    else:
        try:
            messages.append(json.loads(body.decode("utf-8")))
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            raise BufferMcpProtocolError(
                f"Buffer MCP returned invalid JSON: {error}"
            ) from error
    for message in messages:
        if isinstance(message, Mapping) and message.get("id") == request_id:
            return message
    raise BufferMcpProtocolError(
        "Buffer MCP response omitted the requested JSON-RPC message"
    )


def _parse_tool(raw: object) -> _Tool:
    if not isinstance(raw, Mapping):
        raise BufferMcpProtocolError(
            "Buffer MCP tools/list returned a non-object tool"
        )
    name = raw.get("name")
    schema = raw.get("inputSchema")
    if not _safe_identifier(name) or not isinstance(schema, Mapping):
        raise BufferMcpProtocolError(
            "Buffer MCP returned a tool without a valid name/inputSchema"
        )
    if schema.get("type") != "object":
        raise BufferMcpProtocolError(
            f"Buffer MCP tool {name!r} inputSchema is not an object"
        )
    output_schema = raw.get("outputSchema")
    if output_schema is not None and not isinstance(output_schema, Mapping):
        raise BufferMcpProtocolError(
            f"Buffer MCP tool {name!r} outputSchema is invalid"
        )
    annotations = raw.get("annotations")
    return _Tool(
        name=str(name),
        description=" ".join(
            str(value)
            for value in (
                raw.get("title"),
                raw.get("description"),
                (annotations or {}).get("title")
                if isinstance(annotations, Mapping)
                else None,
            )
            if value
        ),
        input_schema=schema,
        output_schema=output_schema,
        annotations=annotations if isinstance(annotations, Mapping) else {},
    )


def _iter_slots(
    schema: Mapping[str, Any], path: tuple[str, ...] = ()
) -> list[_Slot]:
    properties = schema.get("properties")
    if not isinstance(properties, Mapping):
        return []
    slots: list[_Slot] = []
    for raw_name, raw_property in properties.items():
        if not isinstance(raw_name, str) or not isinstance(
            raw_property, Mapping
        ):
            continue
        slot = _Slot(path + (raw_name,), raw_property)
        slots.append(slot)
        if raw_property.get("type") == "object":
            slots.extend(_iter_slots(raw_property, slot.path))
    return slots


def _find_slot(
    schema: Mapping[str, Any], aliases: Sequence[str]
) -> _Slot | None:
    normalised_aliases = tuple(_normalise_key(value) for value in aliases)
    matches = [
        slot
        for slot in _iter_slots(schema)
        if _normalise_key(slot.name) in normalised_aliases
    ]
    if not matches:
        return None
    matches.sort(
        key=lambda slot: (
            normalised_aliases.index(_normalise_key(slot.name)),
            len(slot.path),
            slot.path,
        )
    )
    return matches[0]


def _set_path(target: dict[str, Any], path: Sequence[str], value: Any) -> None:
    cursor = target
    for component in path[:-1]:
        current = cursor.get(component)
        if current is None:
            current = {}
            cursor[component] = current
        if not isinstance(current, dict):
            raise BufferMcpReadinessError(
                f"Buffer tool schema path {'/'.join(path)} is not writable"
            )
        cursor = current
    cursor[path[-1]] = value


def _build_channel_arguments(
    schema: Mapping[str, Any], account_id: str
) -> tuple[dict[str, Any], bool]:
    account_slot = _find_slot(
        schema,
        (
            "organizationId",
            "organization_id",
            "accountId",
            "account_id",
            "workspaceId",
            "workspace_id",
        ),
    )
    arguments: dict[str, Any] = {}
    if account_slot:
        _set_path(arguments, account_slot.path, account_id)
    _fill_schema_constants(schema, arguments)
    missing = _missing_required(schema, arguments)
    if missing:
        raise BufferMcpReadinessError(
            "Buffer channel lookup requires unsupported arguments: "
            + ", ".join(missing)
        )
    return arguments, account_slot is not None


def _build_post_list_arguments(
    schema: Mapping[str, Any],
    account_id: str,
    *,
    channel_ids: Sequence[str],
    due_at_start: datetime,
    due_at_end: datetime,
    after: str | None,
) -> dict[str, Any]:
    _validate_post_window(due_at_start, due_at_end)
    if not channel_ids:
        raise BufferMcpReadinessError(
            "Buffer post lookup requires at least one target channel"
        )

    account_slot = _find_slot(
        schema,
        (
            "organizationId",
            "organization_id",
            "accountId",
            "account_id",
            "workspaceId",
            "workspace_id",
        ),
    )
    channel_slot = _find_slot(schema, ("channelIds", "channel_ids"))
    due_at_slot = _find_slot(schema, ("dueAt", "due_at"))
    first_slot = _find_slot(schema, ("first", "limit", "pageSize"))
    status_slot = _find_slot(schema, ("status", "statuses"))
    after_slot = _find_slot(schema, ("after", "cursor"))
    sort_slot = _find_slot(schema, ("sort", "orderBy"))
    metrics_slot = _find_slot(
        schema, ("includeMetrics", "include_metrics")
    )
    if account_slot is None:
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot be bound to the configured account"
        )
    if channel_slot is None or channel_slot.schema.get("type") != "array":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot be bounded to target channels"
        )
    if due_at_slot is None or due_at_slot.schema.get("type") != "object":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot be bounded to a dueAt window"
        )
    start_slot = _find_slot(due_at_slot.schema, ("start", "from"))
    end_slot = _find_slot(due_at_slot.schema, ("end", "to"))
    if start_slot is None or end_slot is None:
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot bind both dueAt window endpoints"
        )
    if first_slot is None or first_slot.schema.get("type") != "integer":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot request a bounded page size"
        )
    if status_slot is None or status_slot.schema.get("type") != "array":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot restrict cadence statuses"
        )
    if after_slot is None or after_slot.schema.get("type") != "string":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot traverse pagination cursors"
        )
    if sort_slot is None or sort_slot.schema.get("type") != "array":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot request a deterministic sort"
        )
    if metrics_slot is None or metrics_slot.schema.get("type") != "boolean":
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot explicitly disable metrics"
        )

    status_items = status_slot.schema.get("items")
    status_enum = (
        status_items.get("enum") if isinstance(status_items, Mapping) else None
    )
    if not isinstance(status_enum, list):
        raise BufferMcpReadinessError(
            "Buffer post lookup status filter has no finite enum"
        )
    desired_statuses = (
        "scheduled",
        "sending",
        "sent",
        "created",
        "queued",
        "ready",
    )
    statuses = [
        value
        for desired in desired_statuses
        for value in status_enum
        if isinstance(value, str) and _normalise_key(value) == desired
    ]
    if not statuses:
        raise BufferMcpReadinessError(
            "Buffer post lookup exposes no cadence-relevant statuses"
        )

    sort_items = sort_slot.schema.get("items")
    sort_properties = (
        sort_items.get("properties")
        if isinstance(sort_items, Mapping)
        else None
    )
    if not isinstance(sort_properties, Mapping):
        raise BufferMcpReadinessError(
            "Buffer post lookup sort schema is unsupported"
        )
    field_schema = sort_properties.get("field")
    direction_schema = sort_properties.get("direction")
    field_enum = (
        field_schema.get("enum") if isinstance(field_schema, Mapping) else None
    )
    direction_enum = (
        direction_schema.get("enum")
        if isinstance(direction_schema, Mapping)
        else None
    )
    due_at_field = _matching_enum_value(field_enum, "dueat")
    ascending = _matching_enum_value(direction_enum, "asc")
    if due_at_field is None or ascending is None:
        raise BufferMcpReadinessError(
            "Buffer post lookup cannot sort by dueAt ascending"
        )

    maximum = first_slot.schema.get("maximum")
    page_size = _POST_LIST_PAGE_SIZE
    if isinstance(maximum, int) and not isinstance(maximum, bool):
        page_size = min(page_size, maximum)
    if page_size <= 0:
        raise BufferMcpReadinessError(
            "Buffer post lookup page size has no positive bound"
        )

    arguments: dict[str, Any] = {}
    _set_path(arguments, account_slot.path, account_id)
    _set_path(arguments, channel_slot.path, list(channel_ids))
    _set_path(
        arguments,
        due_at_slot.path + start_slot.path,
        _iso_utc(due_at_start),
    )
    _set_path(
        arguments,
        due_at_slot.path + end_slot.path,
        _iso_utc(due_at_end),
    )
    _set_path(arguments, first_slot.path, page_size)
    _set_path(arguments, status_slot.path, statuses)
    _set_path(
        arguments,
        sort_slot.path,
        [{"field": due_at_field, "direction": ascending}],
    )
    _set_path(arguments, metrics_slot.path, False)
    if after is not None:
        if not isinstance(after, str) or not after.strip():
            raise BufferMcpProtocolError(
                "Buffer post lookup pagination cursor is invalid"
            )
        _set_path(arguments, after_slot.path, after)
    _fill_schema_constants(schema, arguments)
    missing = _missing_required(schema, arguments)
    if missing:
        raise BufferMcpReadinessError(
            "Buffer post lookup requires unsupported arguments: "
            + ", ".join(missing)
        )
    return arguments


def _validate_post_window(start: datetime, end: datetime) -> None:
    if start.tzinfo is None or start.utcoffset() is None:
        raise BufferMcpReadinessError(
            "Buffer post lookup dueAt start has no timezone"
        )
    if end.tzinfo is None or end.utcoffset() is None:
        raise BufferMcpReadinessError(
            "Buffer post lookup dueAt end has no timezone"
        )
    if start > end:
        raise BufferMcpReadinessError(
            "Buffer post lookup dueAt window is inverted"
        )


def _matching_enum_value(values: Any, desired: str) -> str | None:
    if not isinstance(values, list):
        return None
    for value in values:
        if isinstance(value, str) and _normalise_key(value) == desired:
            return value
    return None


def _select_account_tool(tools: Sequence[_Tool]) -> _Tool:
    candidates: list[tuple[int, _Tool]] = []
    for tool in tools:
        text = f"{tool.name} {tool.description}".casefold()
        normalised = _normalise_key(text)
        if not any(
            subject in normalised
            for subject in ("account", "organization", "organisation")
        ):
            continue
        if not any(
            action in normalised
            for action in ("get", "list", "current", "authenticated", "retrieve")
        ):
            continue
        if any(
            action in normalised
            for action in ("create", "delete", "remove", "update", "publish")
        ):
            continue
        if tool.annotations.get("readOnlyHint") is False:
            continue
        arguments: dict[str, Any] = {}
        _fill_schema_constants(tool.input_schema, arguments)
        if _missing_required(tool.input_schema, arguments):
            continue
        score = 10
        if "authenticated" in normalised or "getaccount" in normalised:
            score += 5
        if tool.annotations.get("readOnlyHint") is True:
            score += 2
        candidates.append((score, tool))
    return _unique_best_tool(
        candidates,
        absent=(
            "no discovered Buffer tool can verify the authenticated account"
        ),
        ambiguous="Buffer exposed multiple equally suitable account tools",
    )


def _select_channel_tool(tools: Sequence[_Tool], account_id: str) -> _Tool:
    candidates: list[tuple[int, _Tool]] = []
    for tool in tools:
        text = f"{tool.name} {tool.description}".casefold()
        normalised = _normalise_key(text)
        if "channel" not in normalised:
            continue
        if any(
            word in normalised
            for word in ("create", "delete", "remove", "update", "publish")
        ):
            continue
        if tool.annotations.get("readOnlyHint") is False:
            continue
        try:
            _build_channel_arguments(tool.input_schema, account_id)
        except BufferMcpReadinessError:
            continue
        score = 10
        if "list" in normalised or "allchannels" in normalised:
            score += 5
        if "connected" in normalised:
            score += 3
        if tool.annotations.get("readOnlyHint") is True:
            score += 2
        candidates.append((score, tool))
    return _unique_best_tool(
        candidates,
        absent=(
            "no discovered Buffer tool can verify connected destination "
            "channels"
        ),
        ambiguous="Buffer exposed multiple equally suitable channel tools",
    )


def _select_post_list_tool(
    tools: Sequence[_Tool], account_id: str, channel_ids: Sequence[str]
) -> _Tool:
    candidates: list[tuple[int, _Tool]] = []
    for tool in tools:
        text = f"{tool.name} {tool.description}".casefold()
        normalised = _normalise_key(text)
        normalised_name = _normalise_key(tool.name)
        if "post" not in normalised:
            continue
        if not any(
            action in normalised
            for action in ("list", "search", "query", "allposts")
        ):
            continue
        if any(
            action in normalised_name
            for action in (
                "create",
                "delete",
                "remove",
                "editpost",
                "updatepost",
                "movepost",
                "publish",
            )
        ):
            continue
        # A schedule probe must be positively declared read-only.  Treating a
        # missing annotation as harmless could turn the cadence guard itself
        # into a mutation when Buffer changes its tool surface.
        if tool.annotations.get("readOnlyHint") is not True:
            continue
        try:
            _build_post_list_arguments(
                tool.input_schema,
                account_id,
                channel_ids=channel_ids,
                due_at_start=datetime(2000, 1, 1, tzinfo=timezone.utc),
                due_at_end=datetime(2000, 1, 2, tzinfo=timezone.utc),
                after=None,
            )
        except BufferMcpReadinessError:
            continue
        score = 20
        if "listposts" in normalised or "allposts" in normalised:
            score += 5
        candidates.append((score, tool))
    return _unique_best_tool(
        candidates,
        absent=(
            "no discovered read-only Buffer tool can list posts for the "
            "configured account"
        ),
        ambiguous="Buffer exposed multiple equally suitable post-list tools",
    )


def _publish_schema_slots(
    schema: Mapping[str, Any]
) -> tuple[_Slot | None, _Slot | None, _Slot | None, _Slot | None]:
    caption = _find_slot(
        schema, ("text", "caption", "content", "message", "postText")
    )
    channel = _find_slot(
        schema,
        (
            "channelId",
            "channel_id",
            "channelIds",
            "channel_ids",
            "profileId",
            "profile_id",
            "destinationId",
            "destination_id",
        ),
    )
    schedule = _find_slot(
        schema,
        (
            "dueAt",
            "due_at",
            "scheduledFor",
            "scheduled_for",
            "scheduledAt",
            "scheduled_at",
            "publishAt",
            "publish_at",
            "scheduleTime",
            "schedule_time",
        ),
    )
    media = _find_slot(
        schema,
        (
            "assets",
            "videoUrl",
            "video_url",
            "mediaUrl",
            "media_url",
            "assetUrl",
            "asset_url",
            "video",
            "media",
        ),
    )
    return caption, channel, schedule, media


def _select_publish_tool(tools: Sequence[_Tool]) -> _Tool:
    candidates: list[tuple[int, _Tool]] = []
    for tool in tools:
        text = f"{tool.name} {tool.description}".casefold()
        normalised = _normalise_key(text)
        if "post" not in normalised:
            continue
        if not any(
            action in normalised
            for action in ("create", "schedule", "add", "queue", "publish")
        ):
            continue
        if any(
            action in normalised
            for action in ("delete", "remove", "editpost", "updatepost")
        ):
            continue
        if tool.annotations.get("readOnlyHint") is True:
            continue
        caption, channel, schedule, media = _publish_schema_slots(
            tool.input_schema
        )
        if None in (caption, channel, schedule, media):
            continue
        score = 20
        if "createpost" in normalised:
            score += 5
        if "schedule" in normalised:
            score += 2
        if tool.annotations.get("readOnlyHint") is False:
            score += 1
        candidates.append((score, tool))
    return _unique_best_tool(
        candidates,
        absent=(
            "no discovered Buffer create/schedule-post tool can bind caption, "
            "channel, schedule, and video"
        ),
        ambiguous="Buffer exposed multiple equally suitable publish tools",
    )


def _unique_best_tool(
    candidates: Sequence[tuple[int, _Tool]],
    *,
    absent: str,
    ambiguous: str,
) -> _Tool:
    if not candidates:
        raise BufferMcpReadinessError(absent)
    ordered = sorted(candidates, key=lambda item: (-item[0], item[1].name))
    if len(ordered) > 1 and ordered[0][0] == ordered[1][0]:
        raise BufferMcpReadinessError(
            f"{ambiguous}: {ordered[0][1].name}, {ordered[1][1].name}"
        )
    return ordered[0][1]


def _build_publish_arguments(
    schema: Mapping[str, Any],
    *,
    caption: str,
    channel_id: str,
    account_id: str,
    scheduled_for: str,
    media_url: str,
    media_sha256: str,
    title: str = "",
    service: str = "",
) -> dict[str, Any]:
    caption_slot, channel_slot, schedule_slot, media_slot = (
        _publish_schema_slots(schema)
    )
    if None in (caption_slot, channel_slot, schedule_slot, media_slot):
        raise BufferMcpReadinessError(
            "discovered Buffer tool schema no longer binds the full post"
        )
    assert caption_slot and channel_slot and schedule_slot and media_slot
    arguments: dict[str, Any] = {}
    _set_path(arguments, caption_slot.path, caption)
    channel_value: Any = channel_id
    if channel_slot.schema.get("type") == "array":
        channel_value = [channel_id]
    _set_path(arguments, channel_slot.path, channel_value)
    _set_path(arguments, schedule_slot.path, scheduled_for)
    _set_path(
        arguments,
        media_slot.path,
        _media_schema_value(media_slot.schema, media_url),
    )

    account_slot = _find_slot(
        schema,
        (
            "organizationId",
            "organization_id",
            "accountId",
            "account_id",
            "workspaceId",
            "workspace_id",
        ),
    )
    if account_slot:
        _set_path(arguments, account_slot.path, account_id)
    hash_slot = _find_slot(
        schema,
        ("mediaSha256", "media_sha256", "videoSha256", "sha256", "checksum"),
    )
    if hash_slot:
        _set_path(arguments, hash_slot.path, media_sha256)
    _set_known_publish_controls(schema, arguments)
    _set_youtube_metadata(schema, arguments, title, service)
    _fill_schema_constants(schema, arguments)
    missing = _missing_required(schema, arguments)
    if missing:
        raise BufferMcpReadinessError(
            "Buffer publish tool requires unsupported arguments: "
            + ", ".join(missing)
        )
    return arguments


def _media_schema_value(schema: Mapping[str, Any], media_url: str) -> Any:
    schema_type = schema.get("type")
    if schema_type == "string" or schema_type is None:
        return media_url
    if schema_type == "array":
        items = schema.get("items")
        if not isinstance(items, Mapping):
            raise BufferMcpReadinessError(
                "Buffer media array schema does not define its items"
            )
        return [_media_object_value(items, media_url)]
    if schema_type == "object":
        return _media_object_value(schema, media_url)
    raise BufferMcpReadinessError(
        "Buffer publish tool uses an unsupported media schema"
    )


def _media_object_value(
    schema: Mapping[str, Any], media_url: str
) -> dict[str, Any]:
    alternatives = schema.get("anyOf")
    if isinstance(alternatives, list):
        video_alternatives = []
        for alternative in alternatives:
            if not isinstance(alternative, Mapping):
                continue
            properties = alternative.get("properties")
            if isinstance(properties, Mapping) and any(
                _normalise_key(name) == "video" for name in properties
            ):
                video_alternatives.append(alternative)
        if len(video_alternatives) != 1:
            raise BufferMcpReadinessError(
                "Buffer media union does not expose one unambiguous video type"
            )
        return _media_object_value(video_alternatives[0], media_url)
    properties = schema.get("properties")
    if not isinstance(properties, Mapping):
        raise BufferMcpReadinessError(
            "Buffer media object schema has no properties"
        )
    for raw_name, raw_schema in properties.items():
        if (
            _normalise_key(raw_name) == "video"
            and isinstance(raw_schema, Mapping)
        ):
            return {str(raw_name): _media_object_value(raw_schema, media_url)}
    for raw_name, raw_schema in properties.items():
        if (
            _normalise_key(raw_name)
            in {"url", "source", "src", "mediaurl", "videourl"}
            and isinstance(raw_schema, Mapping)
            and raw_schema.get("type") in {None, "string"}
        ):
            return {str(raw_name): media_url}
    raise BufferMcpReadinessError(
        "Buffer media object schema cannot bind a public video URL"
    )


# YouTube's own category id for Comedy. Same constant the manual delivery path
# uses; duplicated rather than imported because `deliver` pulls in the whole
# outbox/ffmpeg world and this module is the adapter the unattended worker runs.
_YOUTUBE_COMEDY_CATEGORY_ID = "23"


def _set_youtube_metadata(
    schema: Mapping[str, Any],
    arguments: dict[str, Any],
    title: str,
    service: str = "",
) -> None:
    """Give YouTube the title and category it refuses a post without.

    Buffer answers a post missing either with HTTP 400: "Invalid post: YouTube
    posts require a title., YouTube posts require a category." Every automatic
    slot that got past the rights and approval gates died here, so the channel
    stayed empty for a reason that had nothing to do with either gate.

    Written through the tool's own schema rather than as a fixed dict, the same
    way every other control in this module is: the shape is Buffer's to change,
    and a hardcoded path that stops matching fails as a rejected post rather
    than as an error anyone would notice.

    Silent without a title: TikTok neither needs nor accepts these, and
    inventing one would publish a guess to his channel.

    Set at the top level rather than through a discovered schema slot, because
    that is the shape the manual path has been publishing with successfully all
    along (deliver.py:508-514) and it is the only shape proven against the real
    API. A schema-driven write looked tidier and silently did nothing when the
    tool declared no metadata property — a fix that no-ops in production while
    passing review is worse than no fix, and this file has already paid for one
    of those today.

    Only for the YouTube channel. `metadata` is keyed by service in Buffer's
    own `create_post` schema — `youtube` requires `title` and `categoryId`,
    `tiktok` declares only an optional `title` — so a YouTube block sent to the
    TikTok channel is metadata for a service that post is not going to. The
    manual path has always gated on `service == "youtube"` (deliver.py:507) and
    that is the shape proven against the real API; this path posts to both
    channels in one loop and had no idea which was which.

    An *unknown* service still gets it, deliberately. Missing metadata is a
    certain HTTP 400 on YouTube — the failure that emptied 2026-08-05 — and
    suppressing on a service lookup that came back blank would turn a schema
    change at Buffer into silence in exactly the place silence costs the most.
    Suppression needs positive knowledge that this channel is something else.
    """
    if not title.strip():
        return
    if service and _normalise_key(service) != "youtube":
        return
    slot = _find_slot(schema, ("metadata", "postMetadata", "post_metadata"))
    payload = {
        "youtube": {
            "title": title.strip()[:100],
            "categoryId": _YOUTUBE_COMEDY_CATEGORY_ID,
            # Buffer's schema names this `privacy` (enum public/private/
            # unlisted), not `privacyStatus`. The wrong key is not rejected —
            # it is dropped — so the post published at YouTube's own default
            # rather than at anything this code asked for.
            "privacy": "public",
        }
    }
    if slot:
        _set_path(arguments, slot.path, payload)
    else:
        arguments["metadata"] = payload


def _set_known_publish_controls(
    schema: Mapping[str, Any], arguments: dict[str, Any]
) -> None:
    controls = (
        (("mode", "shareMode"), "customscheduled"),
        (("schedulingType", "scheduling_type"), "automatic"),
    )
    for aliases, desired in controls:
        slot = _find_slot(schema, aliases)
        if not slot:
            continue
        enum = slot.schema.get("enum")
        if not isinstance(enum, list):
            continue
        for value in enum:
            if _normalise_key(value) == desired:
                _set_path(arguments, slot.path, value)
                break
    draft_slot = _find_slot(schema, ("saveToDraft", "save_to_draft"))
    if draft_slot and draft_slot.schema.get("type") == "boolean":
        _set_path(arguments, draft_slot.path, False)


def _fill_schema_constants(
    schema: Mapping[str, Any],
    value: dict[str, Any],
) -> None:
    properties = schema.get("properties")
    if not isinstance(properties, Mapping):
        return
    for raw_name, raw_property in properties.items():
        if not isinstance(raw_name, str) or not isinstance(
            raw_property, Mapping
        ):
            continue
        if raw_name not in value:
            if "const" in raw_property:
                value[raw_name] = raw_property["const"]
            elif isinstance(raw_property.get("enum"), list) and len(
                raw_property["enum"]
            ) == 1:
                value[raw_name] = raw_property["enum"][0]
            elif "default" in raw_property:
                value[raw_name] = raw_property["default"]
        nested = value.get(raw_name)
        if isinstance(nested, dict):
            _fill_schema_constants(raw_property, nested)


def _missing_required(
    schema: Mapping[str, Any],
    value: object,
    path: tuple[str, ...] = (),
) -> list[str]:
    if schema.get("type") == "array":
        items = schema.get("items")
        if isinstance(items, Mapping) and isinstance(value, list):
            missing: list[str] = []
            for index, item in enumerate(value):
                missing.extend(
                    _missing_required(
                        items, item, path + (str(index),)
                    )
                )
            return missing
        return []
    if schema.get("type") != "object" or not isinstance(value, Mapping):
        return []
    required = schema.get("required")
    properties = schema.get("properties")
    if not isinstance(required, list):
        required = []
    if not isinstance(properties, Mapping):
        properties = {}
    missing = []
    for name in required:
        if not isinstance(name, str):
            continue
        if name not in value:
            missing.append(".".join(path + (name,)))
            continue
        child_schema = properties.get(name)
        if isinstance(child_schema, Mapping):
            missing.extend(
                _missing_required(
                    child_schema, value[name], path + (name,)
                )
            )
    for name, child in value.items():
        if name in required:
            continue
        child_schema = properties.get(name)
        if isinstance(child_schema, Mapping):
            missing.extend(
                _missing_required(child_schema, child, path + (name,))
            )
    return missing


def _successful_tool_payloads(
    result: Mapping[str, Any], operation: str
) -> list[Any]:
    if result.get("isError") is True:
        raise BufferMcpPublishError(
            f"{operation} tool reported an error: {_tool_text(result)}"
        )
    payloads: list[Any] = []
    if "structuredContent" in result:
        structured = result.get("structuredContent")
        if not isinstance(structured, (Mapping, list)):
            raise BufferMcpProtocolError(
                f"{operation} returned invalid structuredContent"
            )
        payloads.append(structured)
    content = result.get("content")
    if content is not None:
        if not isinstance(content, list):
            raise BufferMcpProtocolError(
                f"{operation} returned invalid MCP content"
            )
        for block in content:
            if not isinstance(block, Mapping) or block.get("type") != "text":
                continue
            text = block.get("text")
            if not isinstance(text, str):
                continue
            try:
                payloads.append(json.loads(text))
            except json.JSONDecodeError:
                # Human-readable text is useful for diagnostics, but never
                # sufficient evidence of connected channels or a remote ID.
                continue
    if not payloads:
        raise BufferMcpProtocolError(
            f"{operation} returned no structured/JSON payload"
        )
    failure = _find_failure(payloads)
    if failure:
        raise BufferMcpPublishError(f"{operation} failed: {failure}")
    return payloads


def _tool_text(result: Mapping[str, Any]) -> str:
    texts = []
    content = result.get("content")
    if isinstance(content, list):
        for block in content:
            if isinstance(block, Mapping) and isinstance(
                block.get("text"), str
            ):
                texts.append(block["text"])
    return " ".join(texts)[:500] or "no error detail"


def _find_failure(values: Sequence[Any]) -> str | None:
    def visit(value: Any) -> str | None:
        if isinstance(value, Mapping):
            type_name = value.get("__typename") or value.get("type")
            if isinstance(type_name, str) and _normalise_key(
                type_name
            ).endswith("error"):
                return str(value.get("message") or type_name)[:500]
            if value.get("success") is False:
                return str(value.get("message") or "success=false")[:500]
            status = value.get("status")
            if (
                isinstance(status, str)
                and _normalise_key(status)
                in {"error", "failed", "failure", "rejected"}
            ):
                return str(value.get("message") or status)[:500]
            for nested in value.values():
                found = visit(nested)
                if found:
                    return found
        elif isinstance(value, list):
            for nested in value:
                found = visit(nested)
                if found:
                    return found
        return None

    for value in values:
        found = visit(value)
        if found:
            return found
    return None


def _extract_account_ids(values: Sequence[Any]) -> set[str]:
    found: set[str] = set()

    def visit(value: Any, account_context: bool = False) -> None:
        if isinstance(value, Mapping):
            for raw_key, nested in value.items():
                key = _normalise_key(raw_key)
                if key in {
                    "accountid",
                    "organizationid",
                    "organisationid",
                    "workspaceid",
                } and _safe_identifier(nested):
                    found.add(str(nested))
                nested_context = account_context or key in {
                    "account",
                    "accounts",
                    "organization",
                    "organizations",
                    "organisation",
                    "organisations",
                    "workspace",
                    "workspaces",
                }
                if (
                    nested_context
                    and key == "id"
                    and _safe_identifier(nested)
                ):
                    found.add(str(nested))
                visit(nested, nested_context)
        elif isinstance(value, list):
            for nested in value:
                visit(nested, account_context)

    for value in values:
        visit(value)
    return found


def _extract_channel_records(values: Sequence[Any]) -> list[Mapping[str, Any]]:
    found: list[Mapping[str, Any]] = []
    seen: set[int] = set()

    def visit(value: Any, channel_context: bool = False) -> None:
        if isinstance(value, Mapping):
            if channel_context and _channel_id(value):
                identity = id(value)
                if identity not in seen:
                    seen.add(identity)
                    found.append(value)
            for raw_key, nested in value.items():
                key = _normalise_key(raw_key)
                nested_context = channel_context or (
                    "channel" in key or key in {"profiles", "destinations"}
                )
                visit(nested, nested_context)
        elif isinstance(value, list):
            for nested in value:
                visit(nested, channel_context)

    for value in values:
        visit(value, isinstance(value, list))
    return found


def _channel_id(record: Mapping[str, Any]) -> str | None:
    for raw_key, value in record.items():
        if _normalise_key(raw_key) in {
            "id",
            "channelid",
            "profileid",
            "destinationid",
        } and _safe_identifier(value):
            return str(value)
    return None


def _record_account_ids(record: Mapping[str, Any]) -> set[str]:
    return _extract_account_ids([record])


def _record_service(record: Mapping[str, Any]) -> str:
    """Which network a channel record posts to, or "" if it does not say.

    Buffer's `list_channels` answers `"service": "youtube"` / `"tiktok"`; the
    aliases are here for the same reason every other lookup in this module is
    alias-driven — the field name is Buffer's to rename, and a rename must show
    up as an unknown service rather than as a confident wrong one.
    """
    for raw_key, value in record.items():
        if _normalise_key(raw_key) in {
            "service",
            "servicetype",
            "channeltype",
            "network",
            "platform",
        } and isinstance(value, str):
            cleaned = value.strip()
            if cleaned:
                return cleaned
    return ""


def _record_is_disconnected(record: Mapping[str, Any]) -> bool:
    for raw_key, value in record.items():
        key = _normalise_key(raw_key)
        if (
            key in {"connected", "isconnected", "active", "isactive"}
            and value is False
        ):
            return True
        if key in {
            "disconnected",
            "isdisconnected",
            "locked",
            "islocked",
            "revoked",
        } and value is True:
            return True
        if (
            key in {"status", "connectionstatus"}
            and isinstance(value, str)
            and _normalise_key(value) in _DISCONNECTED_STATUSES
        ):
            return True
    return False


_CADENCE_POST_STATUSES = frozenset(
    {"created", "queued", "ready", "scheduled", "sending", "sent"}
)
_NON_CADENCE_POST_STATUSES = frozenset(
    {"draft", "error", "failed", "needsapproval", "rejected"}
)


def exclude_undelivered_posts(
    posts: Sequence[BufferScheduledPost],
    undelivered_post_ids: Sequence[str] | frozenset[str] | set[str],
) -> tuple[BufferScheduledPost, ...]:
    """Drop posts the delivery ledgers have proven never reached a channel.

    Buffer's "sent" means Buffer finished ITS network hop, not that the
    channel kept the post. On 2026-08-07 TikTok flagged post
    6a760ec7018a9e80fc7fcc45 as potential spam after Buffer reported it sent,
    and that ghost occupied the three-hour cadence window on the TikTok lane —
    a post nobody can watch starving slots that would have been watched.

    Deliberately conservative: only remote post IDs recorded in the
    audit/reconcile delivery ledgers are excluded, never anything inferred
    from status alone, so an exclusion always traces back to Buffer's own
    failure notice for that exact post.
    """

    excluded = {str(post_id) for post_id in undelivered_post_ids}
    if not excluded:
        return tuple(posts)
    # `getattr` rather than attribute access so a malformed record passes
    # through to the caller's own invalid-record rejection instead of dying
    # here with a less specific error.
    return tuple(
        post
        for post in posts
        if getattr(post, "remote_post_id", None) not in excluded
    )
_POST_COLLECTION_KEYS = frozenset(
    {"edges", "items", "nodes", "posts", "results"}
)


class _PostPageKind(Enum):
    TERMINAL = "terminal"
    NEXT = "next"
    AMBIGUOUS = "ambiguous"


@dataclass(frozen=True)
class _PostPageOutcome:
    kind: _PostPageKind
    cursor: str | None = None


def _post_page_outcome(values: Sequence[Any]) -> _PostPageOutcome:
    """Distinguish a proven last page, next cursor, and absent metadata."""

    states: list[tuple[bool, str | None]] = []

    def parse_info(value: Mapping[str, Any]) -> None:
        has_values = [
            nested
            for raw_key, nested in value.items()
            if _normalise_key(raw_key) == "hasnextpage"
        ]
        end_cursor_values = [
            nested
            for raw_key, nested in value.items()
            if _normalise_key(raw_key) == "endcursor"
        ]
        next_cursor_values = [
            nested
            for raw_key, nested in value.items()
            if _normalise_key(raw_key) == "nextcursor"
        ]
        if not has_values and not end_cursor_values and not next_cursor_values:
            return
        if (
            len(has_values) > 1
            or len(end_cursor_values) > 1
            or len(next_cursor_values) > 1
        ):
            raise BufferMcpProtocolError(
                "Buffer post-list pagination fields are ambiguous"
            )
        raw_end_cursor = end_cursor_values[0] if end_cursor_values else None
        raw_next_cursor = next_cursor_values[0] if next_cursor_values else None
        for cursor_value in (raw_end_cursor, raw_next_cursor):
            if cursor_value is not None and not isinstance(cursor_value, str):
                raise BufferMcpProtocolError(
                    "Buffer post-list pagination cursor is invalid"
                )
        end_cursor = (
            raw_end_cursor.strip() if isinstance(raw_end_cursor, str) else None
        ) or None
        next_cursor = (
            raw_next_cursor.strip() if isinstance(raw_next_cursor, str) else None
        ) or None
        if end_cursor is not None and next_cursor is not None and end_cursor != next_cursor:
            raise BufferMcpProtocolError(
                "Buffer post-list pagination cursors conflict"
            )
        cursor = next_cursor or end_cursor
        if has_values:
            has_next = has_values[0]
            if not isinstance(has_next, bool):
                raise BufferMcpProtocolError(
                    "Buffer post-list hasNextPage is not a boolean"
                )
            if not has_next and next_cursor is not None:
                raise BufferMcpProtocolError(
                    "Buffer post-list pagination is contradictory: "
                    "hasNextPage is false but nextCursor is present"
                )
        else:
            has_next = cursor is not None
        if has_next and cursor is None:
            raise BufferMcpProtocolError(
                "Buffer post-list omitted the next page cursor"
            )
        states.append((has_next, cursor if has_next else None))

    def visit(value: Any) -> None:
        if isinstance(value, Mapping):
            parse_info(value)
            for raw_key, nested in value.items():
                if _normalise_key(raw_key) == "pageinfo":
                    if not isinstance(nested, Mapping):
                        raise BufferMcpProtocolError(
                            "Buffer post-list pageInfo is not an object"
                        )
                    parse_info(nested)
                    continue
                if isinstance(nested, (Mapping, list)):
                    visit(nested)
        elif isinstance(value, list):
            for nested in value:
                visit(nested)

    for value in values:
        visit(value)
    if not states:
        if values and all(_inherently_complete_post_payload(value) for value in values):
            return _PostPageOutcome(_PostPageKind.TERMINAL)
        return _PostPageOutcome(_PostPageKind.AMBIGUOUS)
    unique_states = set(states)
    if len(unique_states) != 1:
        raise BufferMcpProtocolError(
            "Buffer post-list returned conflicting pagination state"
        )
    has_next, cursor = unique_states.pop()
    if has_next:
        assert cursor is not None
        return _PostPageOutcome(_PostPageKind.NEXT, cursor)
    return _PostPageOutcome(_PostPageKind.TERMINAL)


def _inherently_complete_post_payload(value: Any) -> bool:
    """Recognize non-paginated shapes whose contents prove completeness."""

    if isinstance(value, list):
        return not value
    if not isinstance(value, Mapping):
        return False

    keys = {_normalise_key(raw_key) for raw_key in value}
    if (
        bool(keys & {"id", "postid"})
        and bool(keys & {"channelid", "destinationid", "profileid"})
        and bool(keys & {"status", "state"})
        and bool(keys & {"dueat", "scheduledat"})
    ):
        # Buffer's live one-post response is the post object itself, not a
        # collection page. There is no hidden sibling page behind that shape.
        return True

    matched = False
    for raw_key, nested in value.items():
        key = _normalise_key(raw_key)
        if key in _POST_COLLECTION_KEYS:
            matched = True
            if not isinstance(nested, (Mapping, list)):
                return False
            if isinstance(nested, list):
                if nested:
                    return False
            elif not _inherently_complete_post_payload(nested):
                return False
        elif key in {"data", "result"} and isinstance(nested, (Mapping, list)):
            matched = True
            if not _inherently_complete_post_payload(nested):
                return False
    return matched


def _extract_scheduled_post_page(
    values: Sequence[Any],
) -> tuple[tuple[BufferScheduledPost, ...], int]:
    """Parse complete Buffer post objects, including its live flat shape."""

    found: dict[str, BufferScheduledPost] = {}
    recognised_payload = False
    record_count = 0

    def field(mapping: Mapping[str, Any], aliases: set[str]) -> Any:
        matches = [
            nested
            for raw_key, nested in mapping.items()
            if _normalise_key(raw_key) in aliases
        ]
        if len(matches) > 1 and any(value != matches[0] for value in matches[1:]):
            raise BufferMcpProtocolError(
                "Buffer post record contains conflicting aliased fields"
            )
        return matches[0] if matches else None

    def parse_instant(value: Any) -> datetime:
        if not isinstance(value, str) or not value.strip():
            raise BufferMcpProtocolError(
                "Buffer post record is missing a dueAt timestamp"
            )
        raw = value.strip()
        if raw.endswith("Z"):
            raw = raw[:-1] + "+00:00"
        try:
            parsed = datetime.fromisoformat(raw)
        except ValueError as error:
            raise BufferMcpProtocolError(
                "Buffer post record has an invalid dueAt timestamp"
            ) from error
        if parsed.tzinfo is None or parsed.utcoffset() is None:
            raise BufferMcpProtocolError(
                "Buffer post record dueAt timestamp has no timezone"
            )
        return parsed.astimezone(timezone.utc)

    def parse_record(value: Any) -> None:
        nonlocal record_count
        record_count += 1
        if not isinstance(value, Mapping):
            raise BufferMcpProtocolError(
                "Buffer post-list contains a non-object record"
            )
        mapping = value
        has_post_fields = any(
            _normalise_key(raw_key)
            in {"channelid", "dueat", "id", "status", "state"}
            for raw_key in mapping
        )
        if not has_post_fields:
            wrappers = [
                nested
                for raw_key, nested in mapping.items()
                if _normalise_key(raw_key) in {"node", "post"}
                and isinstance(nested, Mapping)
            ]
            if len(wrappers) != 1:
                raise BufferMcpProtocolError(
                    "Buffer post-list edge does not contain one post object"
                )
            mapping = wrappers[0]

        remote_post_id = field(mapping, {"id", "postid"})
        channel_id = field(
            mapping,
            {"channelid", "destinationid", "profileid"},
        )
        raw_status = field(mapping, {"state", "status"})
        if not _safe_identifier(remote_post_id) or not _safe_identifier(channel_id):
            raise BufferMcpProtocolError(
                "Buffer post record is missing a valid post/channel ID"
            )
        if not isinstance(raw_status, str) or not raw_status.strip():
            raise BufferMcpProtocolError(
                "Buffer post record is missing a status"
            )
        status = _normalise_key(raw_status)
        if status in _NON_CADENCE_POST_STATUSES:
            return
        if status not in _CADENCE_POST_STATUSES:
            raise BufferMcpProtocolError(
                f"Buffer post record has an unknown status: {raw_status[:80]}"
            )
        due_at = parse_instant(field(mapping, {"dueat", "scheduledat"}))
        post = BufferScheduledPost(
            remote_post_id=str(remote_post_id),
            channel_id=str(channel_id),
            due_at=due_at,
            status=status,
        )
        prior = found.get(post.remote_post_id)
        if prior is not None and prior != post:
            raise BufferMcpProtocolError(
                "Buffer returned conflicting records for one remote post ID"
            )
        found[post.remote_post_id] = post

    def visit_payload(value: Any) -> bool:
        nonlocal recognised_payload
        if isinstance(value, list):
            recognised_payload = True
            for nested in value:
                parse_record(nested)
            return True
        if not isinstance(value, Mapping):
            return False
        if all(
            field(value, aliases) is not None
            for aliases in (
                {"id", "postid"},
                {"channelid", "destinationid", "profileid"},
                {"state", "status"},
            )
        ):
            recognised_payload = True
            parse_record(value)
            return True

        matched = False
        for raw_key, nested in value.items():
            key = _normalise_key(raw_key)
            if key in _POST_COLLECTION_KEYS:
                matched = True
                if isinstance(nested, list):
                    recognised_payload = True
                    for item in nested:
                        parse_record(item)
                elif isinstance(nested, Mapping):
                    if not visit_payload(nested):
                        raise BufferMcpProtocolError(
                            "Buffer post-list collection has an unknown shape"
                        )
                else:
                    raise BufferMcpProtocolError(
                        "Buffer post-list collection is not an object or array"
                    )
            elif key in {"data", "result"} and isinstance(
                nested, (Mapping, list)
            ):
                matched = visit_payload(nested) or matched
        return matched

    for value in values:
        if not visit_payload(value):
            raise BufferMcpProtocolError(
                "Buffer scheduled-post lookup returned an unknown shape"
            )
    if not recognised_payload:
        raise BufferMcpProtocolError(
            "Buffer scheduled-post lookup did not prove an empty or complete ledger"
        )
    posts = tuple(
        sorted(found.values(), key=lambda post: (post.due_at, post.remote_post_id))
    )
    return posts, record_count


def _extract_scheduled_posts(
    values: Sequence[Any],
) -> tuple[BufferScheduledPost, ...]:
    """Compatibility wrapper for callers that only need one complete page."""

    posts, _record_count = _extract_scheduled_post_page(values)
    return posts


def _post_id_diagnostic(values: Sequence[Any]) -> str:
    """Describe the *shape* of a publish payload we could not read an ID from.

    Twice now — slot `2026-08-05#8` and `2026-08-06#2` — a post was created on
    the channel and the worker recorded the slot `failed`, because
    `_extract_remote_post_id` returned None and the error said only that it had.
    "Did not return a structured remote post ID" cannot distinguish "the ID was
    somewhere else in the payload" from "the status was one we do not accept",
    so neither failure could be diagnosed without spending another live publish
    to reproduce it. The payload is the one piece of evidence that is present at
    exactly the moment it is needed and gone forever afterwards.

    Structure only: key names, and the `id`/`status` pairs that are the whole
    question. Never `text`, captions, URLs or asset bodies — this string is
    written to the publication journal, and a caption is not diagnostic.

    Best-effort by construction. A publish that already failed must not fail
    differently because describing it raised.
    """
    try:
        shapes: list[str] = []
        pairs: list[str] = []

        def visit(value: Any, depth: int) -> None:
            if len(shapes) > 12 or depth > 6:
                return
            if isinstance(value, Mapping):
                keys = sorted(_normalise_key(key) for key in value)
                shapes.append("{" + ",".join(keys[:20]) + "}")
                found_id = next(
                    (
                        nested
                        for key, nested in value.items()
                        if _normalise_key(key) == "id"
                        and _safe_identifier(nested)
                    ),
                    None,
                )
                found_status = next(
                    (
                        nested
                        for key, nested in value.items()
                        if _normalise_key(key) in {"status", "state"}
                        and isinstance(nested, str)
                    ),
                    None,
                )
                if found_id is not None or found_status is not None:
                    pairs.append(f"id={found_id!r},status={found_status!r}")
                for nested in value.values():
                    visit(nested, depth + 1)
            elif isinstance(value, list):
                for nested in value[:5]:
                    visit(nested, depth + 1)

        for value in values:
            visit(value, 0)
        detail = "; shapes=" + " ".join(shapes[:12]) if shapes else ""
        if pairs:
            detail += "; candidates=" + " ".join(pairs[:6])
        return detail[:400]
    except Exception:  # noqa: BLE001 - diagnostics never break a publish
        return ""


def _extract_remote_post_id(
    values: Sequence[Any],
    *,
    expected_channel_id: str | None = None,
    expected_scheduled_for: str | None = None,
) -> str | None:
    accepted_statuses = {
        "created",
        "queued",
        "ready",
        "scheduled",
    }
    candidates: list[str] = []

    def field(mapping: Mapping, aliases: set[str]) -> Any:
        matches = [
            nested
            for raw_key, nested in mapping.items()
            if _normalise_key(raw_key) in aliases
        ]
        if len(matches) > 1 and any(
            value != matches[0] for value in matches[1:]
        ):
            raise BufferMcpPublishError(
                "Buffer publish result contains conflicting aliased fields"
            )
        return matches[0] if matches else None

    def instant(value: Any) -> datetime | None:
        if not isinstance(value, str) or not value.strip():
            return None
        raw = value.strip()
        if raw.endswith("Z"):
            raw = raw[:-1] + "+00:00"
        try:
            parsed = datetime.fromisoformat(raw)
        except ValueError:
            return None
        if parsed.tzinfo is None or parsed.utcoffset() is None:
            return None
        return parsed.astimezone(timezone.utc)

    expected_instant = instant(expected_scheduled_for)

    def matches_binding(
        mapping: Mapping,
        *,
        require_complete: bool,
    ) -> bool:
        channel_id = field(mapping, {"channelid", "profileid"})
        due_at = field(mapping, {"dueat", "scheduledfor", "scheduledat"})
        if require_complete and (
            not _safe_identifier(channel_id) or instant(due_at) is None
        ):
            return False
        if (
            channel_id is not None
            and expected_channel_id is not None
            and str(channel_id) != expected_channel_id
        ):
            return False
        parsed_due_at = instant(due_at)
        if (
            due_at is not None
            and expected_instant is not None
            # Buffer preserves only millisecond precision even when the MCP
            # request carries Python's six-digit microseconds.  Treat that
            # provider truncation as the same instant; larger drift still
            # fails the request binding and cannot become a receipt.
            and (
                parsed_due_at is None
                or abs(parsed_due_at - expected_instant) >= timedelta(seconds=1)
            )
        ):
            return False
        return True

    def post_fields(mapping: Mapping) -> tuple[str | None, str]:
        post_id = next(
            (
                str(field_value)
                for field_key, field_value in mapping.items()
                if _normalise_key(field_key) == "id"
                and _safe_identifier(field_value)
            ),
            None,
        )
        status = next(
            (
                _normalise_key(field_value)
                for field_key, field_value in mapping.items()
                if _normalise_key(field_key) in {"status", "state"}
                and isinstance(field_value, str)
            ),
            "",
        )
        return post_id, status

    def visit(value: Any, *, explicit_post: bool = False) -> None:
        if isinstance(value, Mapping):
            # Buffer does not always wrap the post in a `post` key. On
            # 2026-08-06 two consecutive slots — KSI at 04:51 and Kai Cenat at
            # 07:51 — were rendered, accepted by Buffer, given a real post ID
            # and status "scheduled", and then recorded as FAILED here, because
            # this only looked one level down from a key named `post`. The
            # owner woke up to one video instead of three, and the videos he
            # was missing were sitting on Buffer's queue the whole time.
            #
            # So a complete flat mapping that looks like a post IS one. Its
            # channel and dueAt must still bind to the exact publish request;
            # a generic job/asset success object is not publication evidence.
            flat_id, flat_status = post_fields(value)
            if (
                flat_id
                and flat_status in accepted_statuses
                and matches_binding(
                    value,
                    require_complete=not explicit_post,
                )
            ):
                candidates.append(flat_id)
            for raw_key, nested in value.items():
                visit(
                    nested,
                    explicit_post=(
                        _normalise_key(raw_key) == "post"
                        and isinstance(nested, Mapping)
                    ),
                )
        elif isinstance(value, list):
            for nested in value:
                visit(nested)

    for value in values:
        visit(value)
    unique = list(dict.fromkeys(candidates))
    if len(unique) == 1:
        return unique[0]
    if len(unique) > 1:
        raise BufferMcpPublishError(
            "Buffer tool returned multiple scheduled post IDs"
        )
    return None
