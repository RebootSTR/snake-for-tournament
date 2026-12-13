"""Проверки подсчёта этапов и повторного импорта истории Arena."""
import json
import sys
import tempfile
import unittest
from argparse import Namespace
from pathlib import Path
from unittest.mock import patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parent))
import arena_history


def recording(*survivors, players=4):
    frames = []
    for turn, alive in enumerate(survivors):
        snakes = [{"Name": "FatTastySnakie" if i == 0 else str(i), "ID": str(i),
                   "Death": None if i in alive else {"Turn": turn}} for i in range(players)]
        frames.append({"Turn": turn, "Snakes": snakes})
    return {"id": str(uuid4()), "game_type": "standard", "status": "finished",
            "created_at": "2026-12-11T12:01:00Z", "board": "11x11", "frames": frames}


class ArenaHistoryTest(unittest.TestCase):
    def test_direct_duel_only_counts_the_duel(self):
        for final, won in [([0], True), ([1], False), ([], False)]:
            with self.subTest(final=final):
                game = recording(range(2), final, players=2)
                self.assertEqual(arena_history.outcomes(game), ({1: won}, won))

    def test_duplicate_ids_cannot_turn_a_four_player_match_into_a_duel(self):
        game = recording(range(4), [0])
        for snake in game["frames"][0]["Snakes"][2:]:
            snake["ID"] = "1"
        with self.assertRaises(ValueError):
            arena_history.outcomes(game)

    def test_skip_duel_when_both_rivals_die(self):
        game = recording(range(4), [0, 1, 2], [0])
        self.assertEqual(arena_history.outcomes(game), ({3: True, 2: True}, True))

    def test_tied_death_is_a_loss_even_when_everyone_dies(self):
        game = recording(range(4), [0, 1], [])
        self.assertEqual(arena_history.outcomes(game), ({3: True, 1: False}, False))

    def test_our_death_does_not_count_later_phases(self):
        game = recording(range(4), [1, 2, 3], [1, 2], [1])
        self.assertEqual(arena_history.outcomes(game), ({3: False}, False))

    def test_unfinished_recording_is_rejected(self):
        with self.assertRaises(ValueError):
            arena_history.outcomes(recording(range(4), [0, 2]))

    def test_import_only_listed_games_and_reject_double_counting(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(arena_history, "ROOT", Path(tmp).resolve()):
            games = Path(tmp) / "games"
            game = recording(range(4), [0, 1], [1])
            pilot = recording(range(4), [0])
            for folder in (games / "one", games / "two"):
                (folder / "details").mkdir(parents=True)
                for data in (game, pilot):
                    (folder / "details" / (data["id"] + ".json")).write_text(json.dumps(data))
                (folder / "results.jsonl").write_text((json.dumps({"id": game["id"]}) + "\n") * 2)
            args = Namespace(expected=None, version="build", variant="base", note=None)
            series = {}
            with patch("builtins.print"):
                arena_history.update(series, games / "one", args)
                self.assertEqual(series["one"]["expected"], 20)
                args.expected = 100
                arena_history.update(series, games / "one", args)
                args.expected = None
                arena_history.update(series, games / "one", args)
                self.assertEqual(series["one"]["expected"], 100)
                with self.assertRaises(ValueError):
                    arena_history.update(series, games / "two", args)
            self.assertEqual(series["one"]["ids"], [game["id"]])
            self.assertEqual(series["one"]["stages"], {"3": [1, 0], "2": [0, 0], "1": [0, 1]})


if __name__ == "__main__":
    unittest.main()
