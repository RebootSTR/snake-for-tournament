"""Собрать признаки и фактические ходы соперников из полных записей Arena."""

import argparse
import json
import os
import sys
from multiprocessing import Pool
from pathlib import Path

import numpy as np

SPARRING = Path(__file__).resolve().parents[1]
ROOT = SPARRING.parents[1]
sys.path.insert(0, str(SPARRING))  # Явный локальный импорт для python -I.
from features import DIRS, FEATURES, H, W, dir_of, idx, move_features

OURS = {"FatTastySnakie", "FatTastySnakie-Local"}
DEFAULT_DATASET = ROOT / "games/sparring/dataset.npz"


def point(cell):
    return cell["X"], cell["Y"]


def read_game(job):
    path, our_names = job
    with path.open(encoding="utf-8") as stream:
        game = json.load(stream)
    if (game.get("game_type", "").lower() != "standard" or game.get("board") != f"{W}x{H}"
            or game.get("status") != "finished"):
        return None

    frames = game["frames"]
    positions = []
    directions = []
    errors = 0
    for frame, following in zip(frames, frames[1:]):
        if following["Turn"] != frame["Turn"] + 1:
            continue
        alive = [snake for snake in frame["Snakes"] if snake["Death"] is None]
        if len(alive) < 2:
            break
        snakes = [
            {"id": snake["ID"], "body": [point(cell) for cell in snake["Body"]], "health": snake["Health"]}
            for snake in alive
        ]
        next_by_id = {snake["ID"]: snake for snake in following["Snakes"]}
        food = {idx(point(cell)) for cell in frame["Food"]}
        for i, snake in enumerate(alive):
            after = next_by_id.get(snake["ID"])
            if snake["Name"] in our_names or after is None or not after["Body"]:
                continue
            body = snakes[i]["body"]
            move = dir_of(body[0], point(after["Body"][0]))
            if move is None:
                continue
            # Ошибка в кадре t+1 относится к запросу на ходу t.
            if after["Error"]:
                errors += 1
                continue
            last_move = dir_of(body[1], body[0]) if len(body) > 1 else None
            positions.append(move_features(snakes, food, i, last_move))
            directions.append(move)

    return (game["id"], np.asarray(positions, dtype=np.float32).reshape(-1, len(DIRS), len(FEATURES)),
            np.asarray(directions, dtype=np.uint8), errors)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("details", nargs="*", type=Path, help="каталоги details (по умолчанию games/*/details)")
    parser.add_argument("--out", type=Path, default=DEFAULT_DATASET)
    parser.add_argument("--jobs", type=int, default=min(8, os.cpu_count() or 1))
    parser.add_argument("--our-name", action="append", default=[], help="дополнительное имя нашей змейки")
    args = parser.parse_args()
    if args.jobs < 1:
        parser.error("--jobs должен быть положительным")

    dirs = args.details or (ROOT / "games").glob("*/details")
    paths = sorted({path.resolve() for directory in dirs for path in directory.glob("*.json")})
    if not paths:
        parser.error("нет записей *.json в каталогах details")
    for directory in args.details:
        if not any(directory.glob("*.json")):
            parser.error(f"{directory}: нет записей *.json")

    names = OURS | set(args.our_name)
    print(f"Записей для разбора: {len(paths)}", flush=True)
    with Pool(min(args.jobs, len(paths))) as pool:
        parts = pool.imap(read_game, ((path, names) for path in paths), chunksize=2)
        games = {}
        for part in parts:
            if part is not None:
                game_id, positions, directions, errors = part
                if directions.size:
                    games.setdefault(game_id, (positions, directions, errors))
    if not games:
        parser.error("нет ходов соперников в законченных играх Standard 11×11")

    parts = [games[game_id] for game_id in sorted(games)]
    positions = np.concatenate([part[0] for part in parts])
    directions = np.concatenate([part[1] for part in parts])
    game_index = np.repeat(np.arange(len(games), dtype=np.int32), [len(part[1]) for part in parts])
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("wb") as stream:
        np.savez_compressed(stream, X=positions, y=directions, game=game_index, features=FEATURES)

    print(f"{len(games)} игр, {len(directions)} ходов; исключено ходов с ошибкой: {sum(p[2] for p in parts)}")
    print(f"Датасет: {args.out}")


if __name__ == "__main__":
    main()
