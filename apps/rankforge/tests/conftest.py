import os

# The judge is a network call and a real charge; tests must not make either.
os.environ.setdefault("RANKFORGE_JUDGE_OFFLINE", "1")
# And never shell out to his real Claude CLI from a test.
#
# The judge now prefers his Max-plan CLI over the metered API, which is right
# in production and unacceptable here: without this the suite spawned a real
# subagent per judged question and went from six seconds to sixty-six, billing
# his subscription to run unit tests. A test that reaches the network or his
# account is not a unit test.
os.environ.setdefault("RANKFORGE_JUDGE_NO_CLI", "1")
# And never ring his phone from a test.
#
# Roughly twenty tests take a slot all the way to `posted`, and the worker now
# tells him when that happens. Without this, one `pytest -q` fires twenty real
# macOS notifications claiming videos went live that never left the temp
# directory. The one test that asserts the notification really rings clears
# this itself, so the behavior is still covered rather than switched off.
os.environ.setdefault("RANKFORGE_NO_NOTIFY", "1")
