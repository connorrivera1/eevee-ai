from __future__ import annotations

import json
import sys
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

import pytest

RANKFORGE_ROOT = Path(__file__).resolve().parents[1]
if str(RANKFORGE_ROOT) not in sys.path:
    sys.path.insert(0, str(RANKFORGE_ROOT))

from rf import autonomy_worker as worker_module
from rf.autonomy_worker import RankForgeDraftProducer, WorkerExecutionError


def test_private_producer_reports_the_real_five_clip_contract(tmp_path: Path) -> None:
    projects_dir = tmp_path / "projects"
    projects_dir.mkdir()
    partial_records = [
        {
            "id": f"clip-{index}",
            "file": f"{index:02d}_clip.mp4",
            "url": f"https://media.example/clip-{index}",
            "channel": f"Creator {index}",
            "license": "unknown",
        }
        for index in range(1, 4)
    ]

    def fake_source(project_dir, _topic, _count, query_extra=""):
        (project_dir / "clips.json").write_text(json.dumps(partial_records))
        return partial_records

    with (
        mock.patch.object(worker_module, "PROJECTS_DIR", projects_dir),
        mock.patch.object(worker_module, "ensure_dirs"),
        mock.patch("rf.sourcing.source_clips", side_effect=fake_source),
        mock.patch("rf.editing.edit_project") as edit_project,
        mock.patch("rf.publish.publish_project") as publish_project,
    ):
        with pytest.raises(WorkerExecutionError) as caught:
            RankForgeDraftProducer().produce_private(
                topic="Funniest CoryxKenshin Moments",
                candidate_count=5,
                slot_id="2026-08-10#5",
                now=datetime(2026, 8, 10, 22, tzinfo=timezone.utc),
            )

    assert str(caught.value) == (
        "automatic sourcing produced 3/5 eligible fresh clips; all 5 are required"
    )
    edit_project.assert_not_called()
    publish_project.assert_not_called()
