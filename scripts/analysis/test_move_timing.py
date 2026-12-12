"""Проверки привязки запросов /move к кадрам Arena."""
import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from move_timing import TIMES, match_turns, read_log


class TimingTest(unittest.TestCase):
    def setUp(self):
        def frame(turn, status, latency, *, dead=False):
            return {"Turn": turn, "Snakes": [
                {"ID": "other", "Name": "other", "Death": None},
                {"ID": "me", "Name": "ours", "Death": {"Turn": turn} if dead else None,
                 "Latency": str(latency), "StatusCode": status, "Error": "" if status else "timeout"},
            ]}
        self.game = {"id": "test", "frames": [
            frame(0, 0, 0), frame(1, 200, 21), frame(2, 0, 500, dead=True),
        ]}

    def log(self, turn, **overrides):
        sample = dict.fromkeys(TIMES, 0)
        sample.update(game="test", snake="me", turn=turn, opponents=1, revision=2,
                      handler_resumed=True, timeout_ms=500, budget_ms=350, elapsed_us=1540)
        sample.update(overrides)
        return "INFO move_timing: move_timing " + json.dumps(sample) + "   "

    def rows(self, *logs):
        return list(match_turns(self.game, "ours", read_log(logs)))

    def test_request_maps_to_following_frame_including_fatal_timeout(self):
        first, last = self.rows(self.log(1), "server started", self.log(0))
        self.assertEqual((first["turn"], first["arena_ms"], first["outside_ms"]), (0, "21", 19.46))
        self.assertEqual((last["turn"], last["error"], last["elapsed_us"]), (1, "timeout", 1540))
        self.assertNotIn("outside_ms", last)

    def test_never_picks_arbitrary_sample_or_another_snake(self):
        first, last = self.rows(self.log(0), self.log(0), self.log(1, snake="other"), self.log(1, game="g"))
        self.assertEqual((first["match"], last["match"]), ("duplicate", "missing"))
        self.assertNotIn("elapsed_us", first)
        self.assertNotIn("elapsed_us", last)

    def test_cancelled_and_mismatched_results(self):
        first, last = self.rows(self.log(0, handler_resumed=False), self.log(1, opponents=2))
        self.assertNotIn("outside_ms", first)
        self.assertEqual(last["match"], "mismatch")

    def test_reject_frame_gap(self):
        self.game["frames"].pop(1)
        with self.assertRaises(ValueError):
            self.rows()


if __name__ == "__main__":
    unittest.main()
