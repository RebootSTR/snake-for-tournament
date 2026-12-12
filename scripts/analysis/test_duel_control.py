"""Проверки разбора дуэлей без сетевых запросов."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import duel_control as dc


def recording(start, duration):
    frames = []
    for t in range(start + duration + 1):
        snakes = []
        for i, (x, y) in enumerate([(5, 5), (9, 9), (0, 0), (0, 10)]):
            death = [None, start + duration, start, 1][i]
            snakes.append({
                "Name": "FatTastySnakie" if not i else str(i), "ID": i,
                "Death": {"Turn": death, "Cause": "self-collision"}
                if death is not None and t >= death else None,
                "Body": [{"X": x, "Y": y}] * (4 if not i else 3),
            })
        frames.append({"Turn": t, "Snakes": snakes})
    return {"id": "test", "game_type": "standard", "status": "finished",
            "board": "11x11", "frames": frames}


class DuelControlTest(unittest.TestCase):
    def test_equal_arrival_uses_longest_even_after_two_tied_heads(self):
        snakes = [{"id": k, "body": [pos] * 3}
                  for k, pos in enumerate(((4, 5), (6, 5), (5, 6)))]
        self.assertIsNone(dc.cells(snakes)[5, 5])
        snakes[2]["body"].append((5, 7))
        self.assertEqual(dc.cells(snakes)[5, 5], 2)

    def test_skip_missing_duel(self):
        self.assertIsNone(dc.duel(recording(21, 0)))

    def test_only_complete_intervals_count_for_growth(self):
        row = dc.duel(recording(20, 20))
        self.assertEqual(row["first_center"], [20, 0])
        self.assertEqual(row["pressure"][0]["terminal"], [True, False])
        self.assertNotIn("before", row)
        self.assertNotIn("after", row)
        longer = dc.duel(recording(21, 21))
        self.assertEqual(longer["before"][0]["length"], 4)
        self.assertEqual(longer["after"], longer["pressure"][0]["after"])
        self.assertEqual(longer["lead"], [True, False])


if __name__ == "__main__":
    unittest.main()
