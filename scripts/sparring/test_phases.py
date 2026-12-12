"""Проверки парного спарринга без записей Arena и без сборки бота."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from phases import entries, spawn_food


def recording(*turns):
    frames = []
    for turn, alive in enumerate(turns):
        snakes = [
            {"ID": name, "Name": name, "Body": [{"X": x, "Y": 0}], "Health": 100,
             "Death": None if name in alive else {"Cause": "head-collision"}}
            for x, name in enumerate("ABCD")
        ]
        frames.append({"Turn": turn, "Snakes": snakes, "Food": []})
    return {"id": "test", "board": "11x11", "game_type": "standard",
            "status": "finished", "frames": frames}


class PhaseTest(unittest.TestCase):
    def test_skip_missing_stage_and_count_simultaneous_death(self):
        game = recording("ABCD", "ABCD", "AB", "")
        starts = list(entries(game, "A"))
        self.assertEqual(len(starts), 2)
        history, entry, result = starts[0]
        self.assertEqual((history, entry["turn"]), ([], 0))
        self.assertEqual(result, {"advanced": True, "turns": 2})
        history, entry, result = starts[1]
        self.assertEqual([frame["turn"] for frame in history], [0, 1])
        self.assertEqual(entry["turn"], 2)
        self.assertEqual(result, {"advanced": False, "turns": 1})

    def test_stop_when_our_snake_dies(self):
        game = recording("ABCD", "BCD", "BC", "B")
        starts = list(entries(game, "A"))
        self.assertEqual(len(starts), 1)
        self.assertFalse(starts[0][2]["advanced"])

    def test_before_death_keeps_only_the_prefix_before_the_selected_turn(self):
        game = recording("ABCD", "ABCD", "AB", "AB", "B")
        for ahead, start, size, advanced, turns in [(1, 3, 2, False, 1), (2, 2, 2, False, 2),
                                                   (3, 1, 4, True, 1), (4, 0, 4, True, 2)]:
            (prefix, entry, outcome), = entries(game, "A", ahead)
            self.assertEqual(len(prefix), start)
            self.assertEqual(entry["turn"], start)
            self.assertEqual(len(entry["board"]["snakes"]), size)
            self.assertEqual(outcome, {"advanced": advanced, "turns": turns})
        self.assertEqual(list(entries(game, "A", 5)), [])
        self.assertEqual(list(entries(game, "B", 2)), [])

    def test_shared_food_candidates_even_if_only_one_board_is_empty(self):
        # Занятые клетки одинаковы, но в A клетка занята телом, а в B едой.
        cell = {"x": 2, "y": 2}
        shared = 0
        for turn in range(100):
            a = {"snakes": [{"body": [cell]}], "food": []}
            b = {"snakes": [], "food": [cell]}
            spawn_food(a, "pair", turn)
            spawn_food(b, "pair", turn)
            self.assertEqual(len(a["food"]), 1)
            self.assertNotEqual(a["food"][0], cell)
            if len(b["food"]) == 2:
                shared += 1
                self.assertEqual(a["food"][0], b["food"][1])
        self.assertGreater(shared, 0)
        self.assertLess(shared, 100)


if __name__ == "__main__":
    unittest.main()
