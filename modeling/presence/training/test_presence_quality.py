import sys
import unittest
from pathlib import Path

PRESENCE_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PRESENCE_ROOT / "training"))
sys.path.insert(0, str(PRESENCE_ROOT / "runtime"))

from presence_quality import conversational_quality_error


def turn(utterance: str) -> dict:
    return {
        "utterance": utterance,
        "context": [
            {
                "kind": "recent_conversation",
                "content": (
                    "Recent conversation, oldest first:\n"
                    "Connor: Investigate why Meridian's numbers are wrong.\n"
                    "Eevee: Verified: owner's request is ready."
                ),
            }
        ],
    }


class PresenceQualityTests(unittest.TestCase):
    def test_rejects_internal_identifier_in_plain_language_explanation(self):
        response = {
            "speak": "The term was meridian.investigate_customer.",
            "display": "Internal identifier exposed.",
        }
        self.assertEqual(
            conversational_quality_error(
                response, turn("What is all that capability-request stuff?")
            ),
            "it introduced internal process language",
        )

    def test_requires_subject_retention_for_internal_wording_question(self):
        response = {
            "speak": "That was internal wording.",
            "display": "Internal wording leaked.",
        }
        self.assertEqual(
            conversational_quality_error(
                response, turn("What is all that capability-request stuff?")
            ),
            "it dropped the Meridian subject from the follow-up",
        )

    def test_accepts_direct_grounded_translation(self):
        response = {
            "speak": "Internal wording leaked; it referred to Meridian and proved no result.",
            "display": "Meridian result: unverified.",
        }
        self.assertIsNone(
            conversational_quality_error(
                response, turn("What is all that capability-request stuff?")
            )
        )


if __name__ == "__main__":
    unittest.main()
