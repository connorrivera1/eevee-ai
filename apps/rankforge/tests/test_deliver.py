from pathlib import Path



def test_a_publish_too_soon_after_the_last_one_is_refused(tmp_path: Path) -> None:
    """The owner said it twice — "3 videos a day, three hours apart", then
    "STICK to the schedule I said" — and on 2026-08-04 three went out at 15:29,
    16:31 and 16:40 and the channel took a community-guidelines strike.

    The rule lived only in the assistant's attention. Every rule of his that was
    written into this codebase held that day; this one was not, so it did not.
    """
    from datetime import datetime, timedelta, timezone

    import pytest

    from rf.deliver import TooSoonError, require_publish_spacing

    record = tmp_path / "uploads.log"
    now = datetime.now(timezone.utc)

    # No history at all: the first publish of a fresh channel must go through.
    require_publish_spacing(record)

    # 70 minutes — the real gap between the CoryxKenshin and Deji uploads.
    record.write_text(
        f"{(now - timedelta(minutes=70)).isoformat()}\tproj\tFunniest X Moments\n"
    )
    with pytest.raises(TooSoonError) as refused:
        require_publish_spacing(record)
    assert "70 minutes ago" in str(refused.value)

    # Three hours and change: allowed.
    record.write_text(
        f"{(now - timedelta(hours=3, minutes=5)).isoformat()}\tproj\tFunniest X\n"
    )
    require_publish_spacing(record)


def test_the_spacing_override_has_to_be_set_on_purpose(
    tmp_path: Path, monkeypatch
) -> None:
    """An override that is easy to trip is not a guard.

    It exists for the case he actually wants — a manual catch-up he has asked
    for — and requires an explicit environment variable so it cannot be reached
    by an assistant simply wanting to finish.
    """
    from datetime import datetime, timedelta, timezone

    import pytest

    from rf.deliver import TooSoonError, require_publish_spacing

    record = tmp_path / "uploads.log"
    record.write_text(
        f"{(datetime.now(timezone.utc) - timedelta(minutes=5)).isoformat()}\tp\tX\n"
    )
    with pytest.raises(TooSoonError):
        require_publish_spacing(record)

    monkeypatch.setenv("RANKFORGE_ALLOW_CLOSE_PUBLISH", "1")
    require_publish_spacing(record)


def test_the_upload_record_is_written_by_the_step_that_publishes() -> None:
    """The spacing guard is only as good as the log it reads.

    On 2026-08-04 four videos went out while `uploads.log` sat 23 hours stale,
    because only `announce` wrote it and `announce` runs solely from the
    scheduler — which was off. A guard whose evidence is maintained by a
    different, optional step is not a guard.
    """
    import inspect

    from rf import cli

    body = inspect.getsource(cli.cmd_deliver)
    assert "uploads.log" in body, "deliver must record its own uploads"
    assert "require_publish_spacing" in body, "deliver must check spacing"
    # The check has to come before anything is sent, not after.
    assert body.index("require_publish_spacing") < body.index("host_media")


def test_a_dry_run_stops_before_anything_leaves_the_machine() -> None:
    """The only way to exercise the publish path used to be to publish it.

    That is how an unapproved render reached his channel: the "test" was the
    real thing. `--dry-run` has to return before the media is hosted or any
    channel is posted to.
    """
    import inspect

    from rf import cli

    body = inspect.getsource(cli.cmd_deliver)
    # Call sites, not first mentions: both names appear in the function's own
    # import block long before anything is invoked, so a naive `.index()` on the
    # bare name compares against the imports and passes for the wrong reason.
    dry = body.index("dry_run")
    assert dry < body.index("host_media("), "dry run must precede hosting"
    assert dry < body.index("post_to_channel("), "dry run must precede posting"


def test_the_same_episode_cannot_be_published_twice(tmp_path: Path) -> None:
    """Spacing measures time. It does not notice a duplicate.

    On 2026-08-05 the CoryxKenshin episode
    `funniest-coryxkenshin-moments-auto-20260805-023838-1` reached YouTube and
    TikTok three times: 06:43:59Z, 06:44:06Z, and 10:55:53Z. The third was four
    hours after the first, so `require_publish_spacing` passed it without
    complaint — the guard had no idea it had seen that render before. The slug
    was sitting in column two of `uploads.log` the whole time.
    """
    from datetime import datetime, timedelta, timezone

    import pytest

    from rf.deliver import AlreadyPublishedError, require_not_already_published

    record = tmp_path / "uploads.log"
    now = datetime.now(timezone.utc)
    slug = "funniest-coryxkenshin-moments-auto-20260805-023838-1"

    # Nothing published yet: anything may go.
    require_not_already_published(record, slug)

    record.write_text(
        f"{(now - timedelta(hours=4)).isoformat()}\t{slug}\tFunniest Coryxkenshin Moments\n"
    )

    # Four hours later the spacing guard is satisfied. This one must not be.
    with pytest.raises(AlreadyPublishedError) as refused:
        require_not_already_published(record, slug)
    assert slug in str(refused.value)

    # A different episode is exactly what the schedule is for.
    require_not_already_published(record, "funniest-extraemily-moments-auto-1")


def test_the_republish_override_has_to_be_set_on_purpose(
    tmp_path: Path, monkeypatch
) -> None:
    """Re-uploading after a takedown is real, so the door exists — but it is a
    decision someone makes, not a default."""
    from datetime import datetime, timezone

    import pytest

    from rf.deliver import AlreadyPublishedError, require_not_already_published

    record = tmp_path / "uploads.log"
    slug = "funniest-deji-moments-auto-1"
    record.write_text(f"{datetime.now(timezone.utc).isoformat()}\t{slug}\tDeji\n")

    monkeypatch.delenv("RANKFORGE_ALLOW_REPUBLISH", raising=False)
    with pytest.raises(AlreadyPublishedError):
        require_not_already_published(record, slug)

    monkeypatch.setenv("RANKFORGE_ALLOW_REPUBLISH", "1")
    require_not_already_published(record, slug)


def test_deliver_checks_the_duplicate_gate_before_it_sends_anything() -> None:
    """Both guards, and both of them ahead of the first irreversible step."""
    import inspect

    from rf import cli

    body = inspect.getsource(cli.cmd_deliver)
    assert "require_not_already_published" in body, "deliver must refuse duplicates"
    assert body.index("require_not_already_published(") < body.index("host_media(")
    assert body.index("require_not_already_published(") < body.index("post_to_channel(")


def test_the_publish_gate_is_held_across_the_check_and_the_append() -> None:
    """The guards read `uploads.log`; the append that would stop the next run
    happens ~15s later, after hosting and posting. Two runs started inside that
    window both read a stale log — which is what 06:43:59Z and 06:44:06Z, seven
    seconds apart, actually were. The lock has to span both ends."""
    import inspect

    from rf import cli

    body = inspect.getsource(cli.cmd_deliver)
    assert "hold_publish_lock(" in body, "deliver must take the publish lock"
    assert body.index("hold_publish_lock(") < body.index("require_publish_spacing(")
    # Released only after the slug is durably on disk, not before.
    assert body.index("_publish_gate.close()") > body.index("record.open(")


def test_the_publish_lock_actually_excludes_a_second_holder(tmp_path: Path) -> None:
    """Not just that a lock file appears — that it is exclusive."""
    import fcntl

    from rf.deliver import hold_publish_lock

    record = tmp_path / "uploads.log"
    held = hold_publish_lock(record)

    second = open(tmp_path / "uploads.log.lock", "a+")
    try:
        raised = False
        try:
            fcntl.flock(second.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raised = True
        assert raised, "a second deliver must not get the lock while one is held"
    finally:
        second.close()

    # Once the holder lets go, the next run may proceed.
    held.close()
    third = open(tmp_path / "uploads.log.lock", "a+")
    try:
        fcntl.flock(third.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    finally:
        third.close()
