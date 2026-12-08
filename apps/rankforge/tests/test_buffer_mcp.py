from __future__ import annotations

import hashlib
import io
import json
import sys
import tempfile
import unittest
from collections.abc import Mapping
from dataclasses import replace
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any
from unittest import mock
from urllib.error import HTTPError

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import buffer_mcp
from rf.buffer_mcp import (
    BufferMcpAdapter,
    BufferMcpConfig,
    BufferMcpConfigurationError,
    BufferMcpProtocolError,
    BufferMcpPublishError,
    BufferMcpReadinessError,
    BufferPostRequest,
    BufferScheduledPost,
    StreamableHttpMcpTransport,
    _extract_remote_post_id,
    _validate_hosted_media_url,
)


def account_tool() -> dict[str, Any]:
    return {
        "name": "authenticated_account_2a1",
        "description": (
            "Get the authenticated Buffer account and organizations"
        ),
        "annotations": {"readOnlyHint": True},
        "inputSchema": {"type": "object", "properties": {}},
    }


def channel_tool() -> dict[str, Any]:
    return {
        "name": "live_destinations_9f2",
        "description": "List connected Buffer channels for an organization",
        "annotations": {"readOnlyHint": True},
        "inputSchema": {
            "type": "object",
            "properties": {
                "organizationId": {"type": "string"},
            },
            "required": ["organizationId"],
        },
    }


def post_list_tool() -> dict[str, Any]:
    return {
        "name": "query_4c_list_posts",
        "description": "List Buffer posts for an organization",
        "annotations": {"readOnlyHint": True},
        "inputSchema": {
            "type": "object",
            "properties": {
                "organizationId": {"type": "string"},
                "channelIds": {
                    "type": "array",
                    "items": {"type": "string"},
                },
                "dueAt": {
                    "type": "object",
                    "properties": {
                        "start": {"type": "string"},
                        "end": {"type": "string"},
                    },
                },
                "first": {
                    "type": "integer",
                    "exclusiveMinimum": 0,
                    "maximum": 100,
                },
                "status": {
                    "type": "array",
                    "items": {
                        "type": "string",
                        "enum": [
                            "draft",
                            "needs_approval",
                            "scheduled",
                            "sending",
                            "sent",
                            "error",
                        ],
                    },
                },
                "after": {"type": "string"},
                "sort": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "field": {
                                "type": "string",
                                "enum": ["dueAt", "createdAt"],
                            },
                            "direction": {
                                "type": "string",
                                "enum": ["asc", "desc"],
                            },
                        },
                        "required": ["field", "direction"],
                    },
                },
                "includeMetrics": {"type": "boolean"},
            },
            "required": ["organizationId"],
        },
    }


def publish_tool() -> dict[str, Any]:
    return {
        "name": "mutation_7b_create_scheduled_post",
        "description": (
            "Create and schedule a Buffer post with a public video asset"
        ),
        "annotations": {"readOnlyHint": False},
        "inputSchema": {
            "type": "object",
            "properties": {
                "input": {
                    "type": "object",
                    "properties": {
                        "text": {"type": "string"},
                        "channelId": {"type": "string"},
                        "dueAt": {"type": "string", "format": "date-time"},
                        "schedulingType": {
                            "type": "string",
                            "enum": ["automatic"],
                        },
                        "mode": {
                            "type": "string",
                            "enum": ["addToQueue", "customScheduled"],
                        },
                        "assets": {
                            "type": "array",
                            "items": {
                                "anyOf": [
                                    {
                                        "type": "object",
                                        "properties": {
                                            "image": {
                                                "type": "object",
                                                "properties": {
                                                    "url": {
                                                        "type": "string"
                                                    }
                                                },
                                                "required": ["url"],
                                            }
                                        },
                                        "required": ["image"],
                                    },
                                    {
                                        "type": "object",
                                        "properties": {
                                            "video": {
                                                "type": "object",
                                                "properties": {
                                                    "url": {
                                                        "type": "string"
                                                    }
                                                },
                                                "required": ["url"],
                                            }
                                        },
                                        "required": ["video"],
                                    },
                                ]
                            },
                        },
                    },
                    "required": [
                        "text",
                        "channelId",
                        "dueAt",
                        "schedulingType",
                        "mode",
                        "assets",
                    ],
                }
            },
            "required": ["input"],
        },
        "outputSchema": {
            "type": "object",
            "properties": {
                "post": {
                    "type": "object",
                    "properties": {"id": {"type": "string"}},
                    "required": ["id"],
                }
            },
            "required": ["post"],
        },
    }


class FakeTransport:
    def __init__(
        self,
        *,
        tools: list[dict[str, Any]] | None = None,
        channels: Mapping[str, Any] | None = None,
        posts_result: Mapping[str, Any] | None = None,
        posts_results: list[Mapping[str, Any]] | None = None,
        publish_result: Mapping[str, Any] | None = None,
        paginate: bool = False,
    ) -> None:
        self.tools = tools if tools is not None else [
            account_tool(),
            channel_tool(),
            post_list_tool(),
            publish_tool(),
        ]
        self.channels = channels if channels is not None else {
            "organization": {"id": "org-1"},
            "channels": [
                {
                    "id": "channel-1",
                    "service": "youtube",
                    "status": "connected",
                    "organizationId": "org-1",
                }
            ],
        }
        self.publish_result = publish_result or {
            "structuredContent": {
                "post": {
                    "id": "buffer-post-19",
                    "status": "scheduled",
                }
            },
            "isError": False,
        }
        default_posts_result = {
            "structuredContent": {"edges": []},
            "isError": False,
        }
        self.posts_results = list(
            posts_results
            if posts_results is not None
            else [posts_result or default_posts_result]
        )
        self.post_call_count = 0
        self.paginate = paginate
        self.calls: list[tuple[str, Mapping[str, Any] | None]] = []
        self.notifications: list[str] = []

    def request(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> Mapping[str, Any]:
        self.calls.append((method, params))
        if method == "initialize":
            return {
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {"listChanged": True}},
                "serverInfo": {"name": "test-buffer", "version": "1"},
            }
        if method == "tools/list":
            if self.paginate and not (params or {}).get("cursor"):
                return {"tools": self.tools[:1], "nextCursor": "page-2"}
            return {
                "tools": self.tools[1:] if self.paginate else self.tools
            }
        if method == "tools/call":
            name = (params or {}).get("name")
            if name == account_tool()["name"]:
                return {
                    "structuredContent": {
                        "id": "user-1",
                        "organizations": [
                            {"id": "org-1", "name": "Test Organization"}
                        ],
                    },
                    "isError": False,
                }
            if name == channel_tool()["name"]:
                return {
                    "content": [
                        {
                            "type": "text",
                            "text": json.dumps(self.channels),
                        }
                    ],
                    "isError": False,
                }
            if name == post_list_tool()["name"]:
                index = min(
                    self.post_call_count,
                    len(self.posts_results) - 1,
                )
                self.post_call_count += 1
                return self.posts_results[index]
            if name == publish_tool()["name"]:
                return self.publish_result
            raise AssertionError(f"adapter invented an undiscovered tool: {name}")
        raise AssertionError(f"unexpected MCP method: {method}")

    def notify(
        self, method: str, params: Mapping[str, Any] | None = None
    ) -> None:
        self.notifications.append(method)


class BufferMcpAdapterTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        self.video = self.root / "ranking.mp4"
        self.video_bytes = b"exact-rankforge-render"
        self.video.write_bytes(self.video_bytes)
        self.sha256 = hashlib.sha256(self.video_bytes).hexdigest()
        self.scheduled_for = (
            datetime.now(timezone.utc).replace(microsecond=0)
            + timedelta(days=1)
        )
        self.query_start = datetime(2026, 8, 6, 13, 6, tzinfo=timezone.utc)
        self.query_end = datetime(2026, 8, 6, 19, 6, tzinfo=timezone.utc)
        self.config = BufferMcpConfig(
            server_url="https://mcp.buffer.com/mcp",
            api_key="test-only-token",
            account_id="org-1",
            channel_ids=("channel-1",),
        )
        self.verified_media: list[tuple[str, str, int]] = []

    def tearDown(self) -> None:
        self.temporary.cleanup()

    def media_verifier(
        self, media_url: str, sha256: str, size: int
    ) -> None:
        self.verified_media.append((media_url, sha256, size))

    def request(self, **overrides: Any) -> BufferPostRequest:
        values = {
            "media_file": self.video,
            "hosted_media_url": "https://media.example/ranking.mp4",
            "expected_sha256": self.sha256,
            "caption": "Ranking Funniest Pranks Ever",
            "channel_id": "channel-1",
            "scheduled_for": self.scheduled_for,
            "authorization_id": "autonomy-policy-20260725",
            "source_rights": ("creator_permission", "licensed"),
        }
        values.update(overrides)
        return BufferPostRequest(**values)

    def adapter(
        self, transport: FakeTransport | None = None
    ) -> tuple[BufferMcpAdapter, FakeTransport]:
        fake = transport or FakeTransport()
        return (
            BufferMcpAdapter(
                self.config,
                transport=fake,
                media_verifier=self.media_verifier,
            ),
            fake,
        )

    def read_schedule(
        self, adapter: BufferMcpAdapter
    ) -> tuple[BufferScheduledPost, ...]:
        return adapter.scheduled_posts(
            channel_ids=("channel-1",),
            due_at_start=self.query_start,
            due_at_end=self.query_end,
        )

    def test_configuration_fails_closed_without_each_required_boundary(
        self,
    ) -> None:
        cases = [
            (
                BufferMcpConfig(
                    "", "token", "org-1", ("channel-1",)
                ),
                "server",
            ),
            (
                BufferMcpConfig(
                    "https://mcp.buffer.com/mcp",
                    "",
                    "org-1",
                    ("channel-1",),
                ),
                "credential",
            ),
            (
                BufferMcpConfig(
                    "https://mcp.buffer.com/mcp",
                    "token",
                    "",
                    ("channel-1",),
                ),
                "account",
            ),
            (
                BufferMcpConfig(
                    "https://mcp.buffer.com/mcp",
                    "token",
                    "org-1",
                    (),
                ),
                "channels",
            ),
        ]
        for config, message in cases:
            with self.subTest(message), self.assertRaisesRegex(
                BufferMcpConfigurationError, message
            ):
                BufferMcpAdapter(
                    config,
                    transport=FakeTransport(),
                    media_verifier=self.media_verifier,
                )

    def test_configuration_pins_the_official_buffer_mcp_endpoint(self) -> None:
        for server_url in (
            "https://attacker.example/mcp",
            "https://mcp.buffer.com.evil.example/mcp",
            "https://mcp.buffer.com/other",
            "https://mcp.buffer.com/mcp?forward=1",
        ):
            with self.subTest(server_url=server_url), self.assertRaisesRegex(
                BufferMcpConfigurationError, "pinned official"
            ):
                BufferMcpAdapter(
                    BufferMcpConfig(
                        server_url,
                        "token",
                        "org-1",
                        ("channel-1",),
                    ),
                    transport=FakeTransport(),
                    media_verifier=self.media_verifier,
                )

    def test_transport_refuses_redirects_instead_of_forwarding_token(
        self,
    ) -> None:
        transport = StreamableHttpMcpTransport(
            "https://mcp.buffer.com/mcp", "secret-token"
        )
        redirect = HTTPError(
            "https://mcp.buffer.com/mcp",
            302,
            "Found",
            {"Location": "https://attacker.example/steal"},
            io.BytesIO(b"redirect refused"),
        )
        with mock.patch.object(
            transport._opener, "open", side_effect=redirect
        ), self.assertRaisesRegex(BufferMcpProtocolError, "HTTP 302"):
            transport.request("initialize", {})

    def test_connect_initializes_paginates_and_uses_discovered_names(
        self,
    ) -> None:
        adapter, fake = self.adapter(FakeTransport(paginate=True))

        readiness = adapter.connect()

        self.assertEqual(readiness.account_id, "org-1")
        self.assertEqual(readiness.connected_channel_ids, ("channel-1",))
        self.assertEqual(
            readiness.account_tool, "authenticated_account_2a1"
        )
        self.assertEqual(readiness.channel_tool, "live_destinations_9f2")
        self.assertEqual(
            readiness.publish_tool, "mutation_7b_create_scheduled_post"
        )
        self.assertEqual(readiness.post_list_tool, "query_4c_list_posts")
        self.assertEqual(
            fake.notifications, ["notifications/initialized"]
        )
        self.assertEqual(
            [method for method, _params in fake.calls],
            [
                "initialize",
                "tools/list",
                "tools/list",
                "tools/call",
                "tools/call",
            ],
        )
        account_call = fake.calls[-2][1] or {}
        self.assertEqual(
            account_call["name"], "authenticated_account_2a1"
        )
        self.assertEqual(account_call["arguments"], {})
        channel_call = fake.calls[-1][1] or {}
        self.assertEqual(channel_call["name"], "live_destinations_9f2")
        self.assertEqual(
            channel_call["arguments"], {"organizationId": "org-1"}
        )

    def test_reads_the_live_flat_post_shape_without_mutating_buffer(self) -> None:
        flat_post = {
            "id": "remote-kai-1206",
            "status": "scheduled",
            "channelId": "channel-1",
            "dueAt": "2026-08-06T16:06:00.000Z",
        }
        results = (
            {"structuredContent": flat_post, "isError": False},
            {
                "content": [{"type": "text", "text": json.dumps(flat_post)}],
                "isError": False,
            },
            {
                "structuredContent": {
                    "edges": [{"node": flat_post}],
                    "pageInfo": {"hasNextPage": False},
                },
                "isError": False,
            },
        )
        for posts_result in results:
            with self.subTest(result_shape=tuple(posts_result)):
                adapter, fake = self.adapter(
                    FakeTransport(posts_result=posts_result)
                )
                adapter.connect()

                posts = self.read_schedule(adapter)

                self.assertEqual(len(posts), 1)
                self.assertEqual(posts[0].remote_post_id, "remote-kai-1206")
                self.assertEqual(posts[0].channel_id, "channel-1")
                self.assertEqual(posts[0].status, "scheduled")
                self.assertEqual(
                    posts[0].due_at,
                    datetime(2026, 8, 6, 16, 6, tzinfo=timezone.utc),
                )
                post_call = fake.calls[-1][1] or {}
                self.assertEqual(post_call["name"], "query_4c_list_posts")
                self.assertEqual(
                    post_call["arguments"],
                    {
                        "organizationId": "org-1",
                        "channelIds": ["channel-1"],
                        "dueAt": {
                            "start": "2026-08-06T13:06:00Z",
                            "end": "2026-08-06T19:06:00Z",
                        },
                        "first": 100,
                        "status": ["scheduled", "sending", "sent"],
                        "sort": [{"field": "dueAt", "direction": "asc"}],
                        "includeMetrics": False,
                    },
                )

    def test_remote_post_call_failure_is_not_an_empty_schedule(self) -> None:
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "isError": True,
                    "content": [
                        {"type": "text", "text": "Buffer schedule unavailable"}
                    ],
                }
            )
        )
        adapter.connect()

        with self.assertRaisesRegex(
            BufferMcpPublishError, "schedule unavailable"
        ):
            self.read_schedule(adapter)

    def test_ambiguous_remote_post_shape_fails_closed(self) -> None:
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "structuredContent": {"message": "no posts right now"},
                    "isError": False,
                }
            )
        )
        adapter.connect()

        with self.assertRaisesRegex(BufferMcpProtocolError, "unknown shape"):
            self.read_schedule(adapter)

    def test_full_page_without_pagination_proof_cannot_hide_later_conflict(
        self,
    ) -> None:
        first_page = [
            {
                "node": {
                    "id": f"remote-safe-{index}",
                    "status": "sent",
                    "channelId": "channel-1",
                    "dueAt": "2026-08-06T13:06:00Z",
                }
            }
            for index in range(100)
        ]
        hidden_conflict = {
            "node": {
                "id": "remote-hidden-conflict",
                "status": "sent",
                "channelId": "channel-1",
                "dueAt": "2026-08-06T16:06:00Z",
            }
        }
        adapter, fake = self.adapter(
            FakeTransport(
                posts_results=[
                    {
                        "structuredContent": {"edges": first_page},
                        "isError": False,
                    },
                    {
                        "structuredContent": {
                            "edges": [hidden_conflict],
                            "pageInfo": {"hasNextPage": False},
                        },
                        "isError": False,
                    },
                ]
            )
        )
        adapter.connect()

        with self.assertRaisesRegex(
            BufferMcpProtocolError, "terminal pagination proof"
        ):
            self.read_schedule(adapter)

        self.assertEqual(fake.post_call_count, 1)

    def test_nonempty_collection_with_missing_pagination_metadata_is_ambiguous(
        self,
    ) -> None:
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "structuredContent": {
                        "items": [
                            {
                                "id": "remote-one",
                                "status": "sent",
                                "channelId": "channel-1",
                                "dueAt": "2026-08-06T16:06:00Z",
                            }
                        ]
                    },
                    "isError": False,
                }
            )
        )
        adapter.connect()

        with self.assertRaisesRegex(
            BufferMcpProtocolError, "terminal pagination proof"
        ):
            self.read_schedule(adapter)

    def test_known_complete_empty_shapes_need_no_pagination_metadata(self) -> None:
        empty_payloads = (
            {"edges": []},
            [],
            {"data": {"posts": []}},
        )
        for payload in empty_payloads:
            with self.subTest(payload=payload):
                adapter, fake = self.adapter(
                    FakeTransport(
                        posts_result={
                            "structuredContent": payload,
                            "isError": False,
                        }
                    )
                )
                adapter.connect()

                self.assertEqual(self.read_schedule(adapter), ())
                self.assertEqual(fake.post_call_count, 1)

    def test_remote_post_lookup_traverses_relay_cursors(self) -> None:
        first_post = {
            "id": "remote-first",
            "status": "sent",
            "channelId": "channel-1",
            "dueAt": "2026-08-06T14:06:00Z",
        }
        second_post = {
            "id": "remote-second",
            "status": "scheduled",
            "channelId": "channel-1",
            "dueAt": "2026-08-06T18:06:00Z",
        }
        adapter, fake = self.adapter(
            FakeTransport(
                posts_results=[
                    {
                        "structuredContent": {
                            "edges": [{"node": first_post}],
                            "pageInfo": {
                                "hasNextPage": True,
                                "endCursor": "page-2",
                            },
                        },
                        "isError": False,
                    },
                    {
                        "structuredContent": {
                            "edges": [{"node": second_post}],
                            "pageInfo": {
                                "hasNextPage": False,
                                "endCursor": "page-2",
                            },
                        },
                        "isError": False,
                    },
                ]
            )
        )
        adapter.connect()

        posts = self.read_schedule(adapter)

        self.assertEqual(
            [post.remote_post_id for post in posts],
            ["remote-first", "remote-second"],
        )
        post_calls = [
            params
            for method, params in fake.calls
            if method == "tools/call"
            and (params or {}).get("name") == "query_4c_list_posts"
        ]
        self.assertEqual(len(post_calls), 2)
        self.assertNotIn("after", post_calls[0]["arguments"])
        self.assertEqual(post_calls[1]["arguments"]["after"], "page-2")

    def test_remote_post_page_without_required_cursor_fails_closed(self) -> None:
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "structuredContent": {
                        "edges": [],
                        "pageInfo": {"hasNextPage": True},
                    },
                    "isError": False,
                }
            )
        )
        adapter.connect()

        with self.assertRaisesRegex(BufferMcpProtocolError, "omitted.*cursor"):
            self.read_schedule(adapter)

    def test_remote_post_page_with_false_hasnext_and_nextcursor_fails_closed(
        self,
    ) -> None:
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "structuredContent": {
                        "edges": [
                            {
                                "node": {
                                    "id": "remote-visible",
                                    "status": "sent",
                                    "channelId": "channel-1",
                                    "dueAt": "2026-08-06T14:06:00Z",
                                }
                            }
                        ],
                        "pageInfo": {
                            "hasNextPage": False,
                            "nextCursor": "hidden-page",
                        },
                    },
                    "isError": False,
                }
            )
        )
        adapter.connect()

        with self.assertRaisesRegex(BufferMcpProtocolError, "contradictory"):
            self.read_schedule(adapter)

    def test_remote_post_lookup_fails_closed_at_page_cap(self) -> None:
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "structuredContent": {
                        "edges": [],
                        "pageInfo": {
                            "hasNextPage": True,
                            "endCursor": "page-2",
                        },
                    },
                    "isError": False,
                }
            )
        )
        adapter.connect()

        with mock.patch.object(buffer_mcp, "_POST_LIST_MAX_PAGES", 1), (
            self.assertRaisesRegex(BufferMcpProtocolError, "page cap")
        ):
            self.read_schedule(adapter)

    def test_remote_post_lookup_fails_closed_at_record_cap(self) -> None:
        records = [
            {
                "node": {
                    "id": f"remote-{index}",
                    "status": "sent",
                    "channelId": "channel-1",
                    "dueAt": "2026-08-06T16:06:00Z",
                }
            }
            for index in range(2)
        ]
        adapter, _fake = self.adapter(
            FakeTransport(
                posts_result={
                    "structuredContent": {
                        "edges": records,
                        "pageInfo": {"hasNextPage": False},
                    },
                    "isError": False,
                }
            )
        )
        adapter.connect()

        with mock.patch.object(buffer_mcp, "_POST_LIST_MAX_RECORDS", 1), (
            self.assertRaisesRegex(BufferMcpProtocolError, "record cap")
        ):
            self.read_schedule(adapter)

    def test_schedules_exact_hosted_render_with_schema_bound_arguments(
        self,
    ) -> None:
        adapter, fake = self.adapter()

        receipt = adapter.schedule_video(self.request())

        self.assertEqual(receipt.remote_post_id, "buffer-post-19")
        self.assertEqual(
            receipt.tool_name, "mutation_7b_create_scheduled_post"
        )
        self.assertEqual(receipt.media_sha256, self.sha256)
        self.assertEqual(
            self.verified_media,
            [
                (
                    "https://media.example/ranking.mp4",
                    self.sha256,
                    len(self.video_bytes),
                )
            ],
        )
        publish_call = fake.calls[-1][1] or {}
        self.assertEqual(
            publish_call["name"], "mutation_7b_create_scheduled_post"
        )
        self.assertEqual(
            publish_call["arguments"],
            {
                "input": {
                    "text": "Ranking Funniest Pranks Ever",
                    "channelId": "channel-1",
                    "dueAt": (
                        self.scheduled_for.isoformat().replace(
                            "+00:00", "Z"
                        )
                    ),
                    "assets": [
                        {
                            "video": {
                                "url": (
                                    "https://media.example/ranking.mp4"
                                )
                            }
                        }
                    ],
                    "mode": "customScheduled",
                    "schedulingType": "automatic",
                }
            },
        )
        binding = publish_call["_meta"][
            "com.friday.rankforge/buffer-binding"
        ]
        self.assertEqual(binding["mediaSha256"], self.sha256)
        self.assertEqual(binding["mediaFile"], str(self.video.resolve()))
        self.assertEqual(binding["channelId"], "channel-1")
        self.assertEqual(
            binding["authorizationId"], "autonomy-policy-20260725"
        )

    def test_local_hash_mismatch_prevents_media_or_publish_call(self) -> None:
        adapter, fake = self.adapter()

        with self.assertRaisesRegex(
            BufferMcpPublishError, "local media hash"
        ):
            adapter.schedule_video(
                self.request(expected_sha256="0" * 64)
            )

        self.assertEqual(self.verified_media, [])
        publish_names = [
            (params or {}).get("name")
            for method, params in fake.calls
            if method == "tools/call"
        ]
        self.assertEqual(
            publish_names,
            ["authenticated_account_2a1", "live_destinations_9f2"],
        )

    def test_private_review_rights_prevent_publish(self) -> None:
        """Refused by default, and the default is what this pins.

        The owner can take the copyright exposure onto himself with
        `PUBLISH_WITH_OWNER_ASSUMED_RISK`, and when he has, this gate stands
        aside — see `test_owner_assumed_risk_lets_a_private_review_post_through`
        below. With the switch OFF the refusal must still be exactly this, so
        turning it back off is a real off.
        """
        adapter, fake = self.adapter()

        with mock.patch.object(buffer_mcp, "owner_assumed_risk", return_value=False):
            with self.assertRaisesRegex(
                BufferMcpPublishError, "source rights"
            ):
                adapter.schedule_video(
                    self.request(source_rights=("private_review_only",))
                )

        self.assertEqual(self.verified_media, [])
        self.assertNotEqual(
            (fake.calls[-1][1] or {}).get("name"),
            "mutation_7b_create_scheduled_post",
        )

    def test_owner_assumed_risk_lets_a_private_review_post_through(self) -> None:
        """The owner's switch, at the last gate before Buffer.

        Given four times, the last as: "This 'rights review' thing has got to
        go, it keeps stopping the agents from publishing a video." With the
        switch on, a `private_review_only` clip schedules like any other — the
        post is actually created rather than merely not refused.
        """
        adapter, fake = self.adapter()

        with mock.patch.object(buffer_mcp, "owner_assumed_risk", return_value=True):
            adapter.schedule_video(
                self.request(source_rights=("private_review_only",))
            )

        self.assertEqual(
            (fake.calls[-1][1] or {}).get("name"),
            "mutation_7b_create_scheduled_post",
        )

    def test_disconnected_configured_channel_blocks_readiness(self) -> None:
        fake = FakeTransport(
            channels={
                "organization": {"id": "org-1"},
                "channels": [
                    {
                        "id": "channel-1",
                        "status": "disconnected",
                        "organizationId": "org-1",
                    }
                ],
            }
        )
        adapter, _fake = self.adapter(fake)

        with self.assertRaisesRegex(
            BufferMcpReadinessError, "absent or disconnected"
        ):
            adapter.connect()

    def test_no_compatible_discovered_publish_tool_blocks_readiness(
        self,
    ) -> None:
        fake = FakeTransport(
            tools=[
                account_tool(),
                channel_tool(),
                post_list_tool(),
                {
                    "name": "remove_post",
                    "description": "Delete a Buffer post",
                    "inputSchema": {
                        "type": "object",
                        "properties": {"id": {"type": "string"}},
                        "required": ["id"],
                    },
                },
            ]
        )
        adapter, _fake = self.adapter(fake)

        with self.assertRaisesRegex(
            BufferMcpReadinessError, "no discovered Buffer"
        ):
            adapter.connect()

    def test_tool_error_never_becomes_success(self) -> None:
        fake = FakeTransport(
            publish_result={
                "content": [
                    {"type": "text", "text": "rate limit exceeded"}
                ],
                "isError": True,
            }
        )
        adapter, _fake = self.adapter(fake)

        with self.assertRaisesRegex(
            BufferMcpPublishError, "reported an error"
        ):
            adapter.schedule_video(self.request())

    def test_mutation_error_payload_never_becomes_success(self) -> None:
        fake = FakeTransport(
            publish_result={
                "structuredContent": {
                    "data": {
                        "createPost": {
                            "__typename": "MutationError",
                            "message": "media fetch failed",
                        }
                    }
                },
                "isError": False,
            }
        )
        adapter, _fake = self.adapter(fake)

        with self.assertRaisesRegex(
            BufferMcpPublishError, "media fetch failed"
        ):
            adapter.schedule_video(self.request())

    def test_success_text_without_structured_remote_id_is_rejected(
        self,
    ) -> None:
        fake = FakeTransport(
            publish_result={
                "content": [
                    {
                        "type": "text",
                        "text": "Post created successfully, trust me.",
                    }
                ],
                "isError": False,
            }
        )
        adapter, _fake = self.adapter(fake)

        with self.assertRaisesRegex(
            BufferMcpProtocolError, "structured/JSON payload"
        ):
            adapter.schedule_video(self.request())

    def test_json_result_without_remote_post_id_is_rejected(self) -> None:
        fake = FakeTransport(
            publish_result={
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps({"status": "scheduled"}),
                    }
                ],
                "isError": False,
            }
        )
        adapter, _fake = self.adapter(fake)

        with self.assertRaisesRegex(
            BufferMcpPublishError, "remote post ID"
        ):
            adapter.schedule_video(self.request())

    def test_signed_or_expiring_media_url_is_rejected(self) -> None:
        adapter, _fake = self.adapter()

        with self.assertRaisesRegex(
            BufferMcpPublishError, "signed or expiring"
        ):
            adapter.schedule_video(
                self.request(
                    hosted_media_url=(
                        "https://media.example/ranking.mp4"
                        "?X-Amz-Expires=3600"
                    )
                )
            )

    def test_hosted_media_rejects_dns_names_resolving_to_private_ips(
        self,
    ) -> None:
        with mock.patch(
            "rf.util._resolved_public_addresses",
            return_value=None,
        ), self.assertRaisesRegex(
            BufferMcpPublishError, "public HTTPS"
        ):
            _validate_hosted_media_url(
                "https://127.0.0.1.nip.io/video.mp4",
                resolve_host=True,
            )

    def test_only_explicitly_scheduled_post_objects_count_as_success(
        self,
    ) -> None:
        self.assertEqual(
            _extract_remote_post_id(
                [{"post": {"id": "post-123", "status": "scheduled"}}]
            ),
            "post-123",
        )
        self.assertIsNone(
            _extract_remote_post_id(
                [{"post": {"id": "post-123", "status": "pending"}}]
            )
        )
        self.assertIsNone(
            _extract_remote_post_id(
                [{"id": "job-123", "status": "pending"}]
            )
        )
        self.assertIsNone(
            _extract_remote_post_id(
                [{"id": "job-123", "status": "success"}]
            )
        )
        self.assertIsNone(
            _extract_remote_post_id(
                [{"id": "job-123", "status": "scheduled"}]
            )
        )

    def test_an_unwrapped_post_object_is_still_a_published_post(self) -> None:
        """The exact payload Buffer returned on 2026-08-06, flat, no `post` key.

        Two slots that morning — KSI at 04:51 and Kai Cenat at 07:51 — were
        sourced, rendered, accepted by Buffer and given a real post ID with
        status "scheduled", then recorded as failed with
        "did not return a structured remote post ID". The owner was told his
        videos had not gone out. They had. Only the receipt was lost, because
        this looked exclusively one level down from a key named `post`.
        """
        self.assertEqual(
            _extract_remote_post_id(
                [
                    {
                        "id": "6a747ace517d0103c691727a",
                        "status": "scheduled",
                        "channelId": "chan-1",
                        "channelService": "youtube",
                        "dueAt": "2026-08-06T12:21:00Z",
                        "text": "Ranking Funniest Kai Cenat Moments",
                    }
                ]
            ),
            "6a747ace517d0103c691727a",
        )

    def test_flat_publish_receipt_must_match_the_request_binding(self) -> None:
        flat_post = {
            "id": "6a747ace517d0103c691727a",
            "status": "scheduled",
            "channelId": "chan-1",
            "dueAt": "2026-08-06T12:21:00.000Z",
        }
        self.assertEqual(
            _extract_remote_post_id(
                [flat_post],
                expected_channel_id="chan-1",
                expected_scheduled_for="2026-08-06T12:21:00Z",
            ),
            "6a747ace517d0103c691727a",
        )
        self.assertIsNone(
            _extract_remote_post_id(
                [flat_post],
                expected_channel_id="another-channel",
                expected_scheduled_for="2026-08-06T12:21:00Z",
            )
        )
        self.assertIsNone(
            _extract_remote_post_id(
                [flat_post],
                expected_channel_id="chan-1",
                expected_scheduled_for="2026-08-06T12:22:00Z",
            )
        )

    def test_flat_receipt_accepts_buffer_millisecond_precision(self) -> None:
        flat_post = {
            "id": "6a7501109aa78dffa290e49f",
            "status": "scheduled",
            "channelId": "chan-1",
            "dueAt": "2026-08-06T22:17:49.625Z",
        }

        self.assertEqual(
            _extract_remote_post_id(
                [flat_post],
                expected_channel_id="chan-1",
                expected_scheduled_for="2026-08-06T22:17:49.625138Z",
            ),
            "6a7501109aa78dffa290e49f",
        )

    def test_an_unwrapped_object_that_is_not_scheduled_is_not_a_post(
        self,
    ) -> None:
        """The status gate is what keeps this from matching anything with an id."""
        self.assertIsNone(
            _extract_remote_post_id(
                [{"id": "chan-1", "status": "connected", "service": "youtube"}]
            )
        )

    def test_from_env_uses_friday_keychain_when_env_key_is_absent(
        self,
    ) -> None:
        environment = {
            "BUFFER_ORGANIZATION_ID": "org-1",
            "BUFFER_CHANNEL_IDS": "channel-1, channel-2",
        }
        with mock.patch.dict(
            "os.environ", environment, clear=True
        ), mock.patch(
            "rf.buffer_mcp._read_keychain_secret",
            return_value="keychain-token",
        ) as keychain:
            config = BufferMcpConfig.from_env()

        self.assertEqual(config.api_key, "keychain-token")
        self.assertEqual(config.account_id, "org-1")
        self.assertEqual(
            config.channel_ids, ("channel-1", "channel-2")
        )
        keychain.assert_called_once_with(
            "com.friday.desktop.buffer-api-key", "connorrivera"
        )


if __name__ == "__main__":
    unittest.main()


def test_every_caption_carries_a_hook_and_six_hashtags():
    """The owner, after four videos went out with one hashtag between them:
    "you need to add like 5 or 6 hashtags every video and add a funny
    description for each video to keep them engaged."

    The unattended path passes no caption, so whatever `caption_for` produces
    IS the caption on every scheduled post — it cannot be left as a fallback
    nobody looked at.
    """
    from rf.deliver import MAX_HASHTAGS, caption_for

    for topic in [
        "funniest soccer moments",
        "Ranking Funniest Pet Fails",
        "Ranking Funniest Parkour Fails",
        "Ranking Funniest Zoom Call Fails",
    ]:
        caption = caption_for(topic, seed=topic)
        tags = [word for word in caption.split() if word.startswith("#")]
        assert 5 <= len(tags) <= MAX_HASHTAGS, f"{topic}: {len(tags)} tags"
        # A hook, not a label: something before the tags that is not just the
        # topic restated.
        lead = caption.split("#")[0].strip()
        assert lead, topic
        assert lead.casefold() != topic.casefold()
        assert len(lead) > len(topic) // 2


def test_a_video_captions_identically_on_every_channel():
    """Same slug in, same caption out — a video posting twice with two
    different captions reads as a bot."""
    from rf.deliver import caption_for

    slug = "funniest-soccer-moments-20260803-160534"
    first = caption_for("funniest soccer moments", seed=slug)
    second = caption_for("funniest soccer moments", seed=slug)
    assert first == second


class YouTubeMetadataTests(BufferMcpAdapterTests):
    """YouTube refuses a post without a title and a category.

    Every automatic slot that finally cleared the rights and approval gates
    died at Buffer with HTTP 400: "Invalid post: YouTube posts require a
    title., YouTube posts require a category." The manual `rankforge deliver`
    path had always sent both; BufferPostRequest carried no title at all, so
    the scheduled path could not. That asymmetry is what kept the channel empty
    after both gates were opened.
    """

    def test_a_titled_post_carries_youtube_metadata(self) -> None:
        adapter, fake = self.adapter()
        adapter.schedule_video(self.request(title="Funniest Jynxzi Moments"))
        sent = [params for method, params in fake.calls if method == "tools/call"]
        blob = json.dumps(sent)
        self.assertIn("Funniest Jynxzi Moments", blob)
        self.assertIn("categoryId", blob)

    def test_an_untitled_post_sends_no_metadata_at_all(self) -> None:
        # TikTok neither needs nor accepts these, and inventing a title would
        # publish a guess to his channel.
        adapter, fake = self.adapter()
        adapter.schedule_video(self.request(title=""))
        sent = json.dumps([p for m, p in fake.calls if m == "tools/call"])
        self.assertNotIn("categoryId", sent)

    def _two_channel_transport(self, second_service: Any) -> FakeTransport:
        """His real Buffer org: one YouTube channel and one TikTok account."""
        second: dict[str, Any] = {
            "id": "channel-2",
            "status": "connected",
            "organizationId": "org-1",
        }
        if second_service is not None:
            second["service"] = second_service
        return FakeTransport(
            channels={
                "organization": {"id": "org-1"},
                "channels": [
                    {
                        "id": "channel-1",
                        "service": "youtube",
                        "status": "connected",
                        "organizationId": "org-1",
                    },
                    second,
                ],
            }
        )

    def _published_arguments(self, fake: FakeTransport) -> dict[str, Any]:
        posts = [
            params
            for method, params in fake.calls
            if method == "tools/call"
            and (params or {}).get("name") == publish_tool()["name"]
        ]
        self.assertEqual(len(posts), 1)
        return dict((posts[0] or {}).get("arguments") or {})

    def test_the_tiktok_channel_is_not_sent_youtube_metadata(self) -> None:
        # The worker posts the same episode to both channels in one loop, and
        # `metadata` is keyed by service: a `youtube` block on the TikTok post
        # is metadata for a service that post is not going to. The manual path
        # has always gated on `service == "youtube"`; this one could not tell
        # the channels apart at all.
        self.config = replace(self.config, channel_ids=("channel-1", "channel-2"))
        adapter, fake = self.adapter(self._two_channel_transport("tiktok"))
        adapter.schedule_video(
            self.request(channel_id="channel-2", title="Funniest Jynxzi Moments")
        )
        self.assertNotIn("metadata", self._published_arguments(fake))

    def test_a_channel_of_unreported_service_still_gets_its_title(self) -> None:
        # Missing metadata is a certain HTTP 400 on YouTube — the failure that
        # emptied 2026-08-05 — so a blank service lookup must not be read as
        # "not YouTube". Suppression needs positive knowledge.
        self.config = replace(self.config, channel_ids=("channel-1", "channel-2"))
        adapter, fake = self.adapter(self._two_channel_transport(None))
        adapter.schedule_video(
            self.request(channel_id="channel-2", title="Funniest Jynxzi Moments")
        )
        metadata = self._published_arguments(fake).get("metadata")
        self.assertEqual(metadata["youtube"]["title"], "Funniest Jynxzi Moments")

    def test_visibility_uses_the_key_buffer_actually_reads(self) -> None:
        # Buffer's create_post schema names an enum `privacy`, not
        # `privacyStatus`, and drops unknown keys silently — so the old key
        # published at YouTube's default rather than at anything asked for.
        adapter, fake = self.adapter()
        adapter.schedule_video(self.request(title="Funniest Jynxzi Moments"))
        youtube = self._published_arguments(fake)["metadata"]["youtube"]
        self.assertEqual(youtube["privacy"], "public")
        self.assertNotIn("privacyStatus", youtube)
