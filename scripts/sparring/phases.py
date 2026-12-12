"""Парный спарринг с начала этапа или за N ходов до гибели в играх Arena Standard 11×11."""

import argparse
import json
import os
import random
import subprocess
import sys
from collections import defaultdict
from contextlib import ExitStack
from hashlib import blake2s
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent / "analysis"))
from details_to_states import snake, xy
from sparring_server import DEFAULT_MODEL, choose_move, load_weights


def entries(game, name, before_death=None):
    """История до входа, стартовое состояние и фактический исход каждого этапа."""
    if (game["status"] != "finished" or game["game_type"].lower() != "standard"
            or game["board"] != "11x11"):
        raise ValueError("нужна законченная игра Standard 11×11")
    frames = game["frames"]
    own_ids = [s["ID"] for s in frames[0]["Snakes"] if s["Name"] == name]
    if len(own_ids) != 1:
        raise ValueError(f"{game['id']}: ожидалась одна змейка с именем {name}")
    own_id = own_ids[0]
    # Как в deathcheck, исключаем сетевые ограничения на время ответа.
    metadata = {"id": game["id"], "ruleset": {"name": "standard"}, "map": "standard",
                "source": "arena", "timeout": 6_000_000}
    history = []
    start = 0
    for turn, frame in enumerate(frames):
        if turn != frame["Turn"] or frame.get("Hazards"):
            raise ValueError(f"неполная запись или опасные клетки на ходу {turn}")
        alive = [s for s in frame["Snakes"] if s["Death"] is None]
        mine = next((s for s in alive if s["ID"] == own_id), None)
        if history and len(alive) < len(history[-1]["board"]["snakes"]):
            if before_death is None:
                yield history[:start], history[start], {
                    "advanced": mine is not None, "turns": turn - start,
                }
            elif mine is None and turn >= before_death:
                # Отступ отсчитывается от кадра гибели, как в deathcheck.
                # Он может перенести нас в предыдущий этап.
                target = turn - before_death
                size = len(history[target]["board"]["snakes"])
                end = next((s["turn"] for s in history[target + 1:]
                            if len(s["board"]["snakes"]) < size), turn)
                yield history[:target], history[target], {
                    "advanced": end < turn, "turns": end - target,
                }
            if mine is None or len(alive) == 1:
                return
            start = turn
        if mine is None or not 2 <= len(alive) <= 4:
            raise ValueError(f"неожиданное число игроков на ходу {turn}")
        board = {"width": 11, "height": 11, "food": [xy(c) for c in frame["Food"]],
                 "snakes": [snake(s) for s in alive]}
        history.append({"turn": turn, "board": board, "game": metadata, "you": snake(mine)})
    raise ValueError("нет кадра окончания игры")


def spawn_food(board, seed, turn):
    # У A и B одна и та же последовательность кандидатов на каждом ходу.
    # При разной занятости поля выбираем первую доступную клетку этой последовательности.
    rng = random.Random(f"{seed}:{turn}")
    if rng.randrange(100) >= 15 and board["food"]:
        return
    occupied = {(c["x"], c["y"]) for s in board["snakes"] for c in s["body"]}
    occupied.update((c["x"], c["y"]) for c in board["food"])
    cells = list(range(121))
    rng.shuffle(cells)
    for cell in cells:
        x, y = cell % 11, cell // 11
        if (x, y) not in occupied:
            board["food"].append({"x": x, "y": y})
            return


def start_bot(side):
    env = os.environ.copy()
    for option in ("SET", "SETTINGS", "STRATEGIES", "FORECAST"):
        env[f"SNAKE_{option}"] = os.getenv(f"{side}_{option}", "")
    env.pop("SNAKE_TEAM", None)
    binary = os.getenv(f"PHASE_BIN_{side}", "target/release/phasespar")
    return subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            text=True, encoding="utf-8", env=env)


def play(bot, prefix, entry, weights, seed):
    for past in prefix:
        bot.stdin.write(json.dumps({"state": past}) + "\n")
    state = entry
    me = state["you"]["id"]
    key = f'{entry["game"]["id"]}:{seed}'
    trace = blake2s(digest_size=12)
    for turns in range(1, 2001):
        board = state["board"]
        replies = {}
        for opponent in board["snakes"]:
            if opponent["id"] != me:
                request = {"board": board, "turn": state["turn"],
                           "game": {"id": key}, "you": opponent}
                replies[opponent["id"]] = choose_move(request, weights)
        bot.stdin.write(json.dumps({"state": state, "replies": replies}) + "\n")
        bot.stdin.flush()
        line = bot.stdout.readline()
        if not line:
            raise RuntimeError(f"phasespar завершился на ходу {state['turn']}")
        result = json.loads(line)
        trace.update(line.encode())
        if len(result["snakes"]) < len(board["snakes"]):
            return {"advanced": result["death"] is None, "turns": turns,
                    "death": result["death"], "trace": trace.hexdigest()}
        turn = state["turn"] + 1
        board = {"width": 11, "height": 11, "food": result["food"], "snakes": result["snakes"]}
        spawn_food(board, key, turn)
        you = next(s for s in board["snakes"] if s["id"] == me)
        state = {"board": board, "you": you, "turn": turn, "game": entry["game"]}
    raise RuntimeError("этап не завершился за 2000 ходов")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path, help="записи details/*.json")
    parser.add_argument("--name", default="FatTastySnakie")
    parser.add_argument("--opponents", type=int, choices=[1, 2, 3])
    parser.add_argument("--before-death", type=int, metavar="N",
                        help="старт за N ходов до нашей гибели вместо входа в этап")
    parser.add_argument("--seed", type=int, default=os.getenv("SEED", "1"))
    parser.add_argument("--model", type=Path, default=os.getenv("MODEL") or DEFAULT_MODEL)
    args = parser.parse_args()
    if args.before_death is not None and args.before_death <= 0:
        parser.error("--before-death должен быть положительным")
    weights = load_weights(args.model)
    seen = set()
    phases = defaultdict(list)
    with ExitStack() as stack:
        bots = {side: stack.enter_context(start_bot(side)) for side in ("A", "B")}
        for path in sorted(args.files):
            game = json.loads(path.read_text(encoding="utf-8"))
            if game["id"] in seen:
                continue
            seen.add(game["id"])
            for prefix, entry, arena in entries(game, args.name, args.before_death):
                opponents = len(entry["board"]["snakes"]) - 1
                if args.opponents and opponents != args.opponents:
                    continue
                row = {"game": game["id"], "start_turn": entry["turn"],
                       "opponents": opponents, "arena": arena, "seed": args.seed}
                if args.before_death is not None:
                    row["ahead"] = args.before_death
                for side, bot in bots.items():
                    row[side] = play(bot, prefix, entry, weights, args.seed)
                print(json.dumps(row), flush=True)
                phases[opponents].append(row)
    if not phases:
        parser.error("нет подходящих этапов")
    for opponents, rows in sorted(phases.items(), reverse=True):
        counts = [sum(r[key]["advanced"] for r in rows) for key in ("arena", "A", "B")]
        a = sum(r["A"]["advanced"] and not r["B"]["advanced"] for r in rows)
        b = sum(r["B"]["advanced"] and not r["A"]["advanced"] for r in rows)
        matches = [sum(r[side]["advanced"] == r["arena"]["advanced"] for r in rows)
                   for side in ("A", "B")]
        print(f"1 на {opponents} · пар {len(rows)} · успех Arena / A / B "
              f"{counts[0]} / {counts[1]} / {counts[2]} · только A {a} · только B {b} · "
              f"совпадений с записью A / B {matches[0]} / {matches[1]}",
              file=sys.stderr)
        # В дуэли переход к следующему этапу уже означает победу. В группе
        # после перехода мы останавливаемся и дальнейшая судьба неизвестна.
        if args.before_death is not None and opponents == 1:
            kept = [sum(r[side]["advanced"] or r[side]["turns"] > args.before_death
                        for r in rows) for side in ("A", "B")]
            print(f"1 на 1 · пережили исходный ход гибели или выиграли раньше "
                  f"A / B {kept[0]} / {kept[1]} из {len(rows)}", file=sys.stderr)


if __name__ == "__main__":
    try:
        main()
    except BrokenPipeError:
        sys.exit("Прервана связь с phasespar. Проверьте сборку и её файл настроек.")
    except (OSError, ValueError, RuntimeError) as error:
        sys.exit(str(error))
