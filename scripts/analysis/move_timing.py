"""Сопоставить строки move_timing из лога бота с ответами из details/*.json.

python3 -I scripts/analysis/move_timing.py --log games/replit.log games/<серия>/details/*.json > games/times.csv
"""
import argparse
import csv
import json
import math
import sys
from collections import Counter, defaultdict
from pathlib import Path

KEY = ("game", "snake", "turn")
TIMES = ("queue_us", "lock_us", "predict_us", "decide_us", "compute_us", "cpu_us", "elapsed_us")
FIELDS = (*KEY, "opponents", "status", "error", "arena_ms", "match", "revision", "timeout_ms",
          "budget_ms", *TIMES, "handler_resumed", "outside_ms")


def read_log(lines):
    logs = defaultdict(list)
    decoder = json.JSONDecoder()
    for line in lines:
        _, marker, tail = line.partition("move_timing {")
        if not marker:
            continue
        try:
            sample, _ = decoder.raw_decode("{" + tail)
            key = tuple(sample[k] for k in KEY)
            if not all(k in sample for k in (*TIMES, "handler_resumed", "opponents", "revision",
                                             "budget_ms", "timeout_ms")):
                raise ValueError
            logs[key].append(sample)
        except (ValueError, KeyError, TypeError):
            print("Пропущена неполная строка move_timing", file=sys.stderr)
    return logs


def match_turns(game, name, logs):
    frames = game["frames"]
    snakes = [s for s in frames[0]["Snakes"] if s["Name"] == name]
    if len(snakes) != 1:
        raise ValueError(f"{game['id']} — ожидалась одна змейка с именем {name}")
    snake = snakes[0]["ID"]
    for turn, (before, after) in enumerate(zip(frames, frames[1:])):
        if before["Turn"] != turn or after["Turn"] != turn + 1:
            raise ValueError(f"{game['id']} — нарушен порядок кадров, ход {turn}")
        alive = {s["ID"] for s in before["Snakes"] if s["Death"] is None}
        if snake not in alive or len(alive) <= 1:
            break
        # Ход по запросу t попадает в кадр t+1, включая ход гибели.
        response = next((s for s in after["Snakes"] if s["ID"] == snake), None)
        if response is None:
            raise ValueError(f"{game['id']} — нет ответа в кадре {turn + 1}")
        key = (game["id"], snake, turn)
        samples = logs.get(key, [])
        row = dict(zip(KEY, key))
        row.update(opponents=len(alive) - 1, status=response["StatusCode"],
                   error=response["Error"], arena_ms=response["Latency"])
        if len(samples) != 1:
            row["match"] = "duplicate" if samples else "missing"
        elif samples[0]["opponents"] != row["opponents"]:
            row["match"] = "mismatch"
        else:
            row["match"] = "ok"
            sample = samples[0]
            row.update({k: sample[k] for k in (*TIMES, "revision", "budget_ms", "timeout_ms",
                                             "handler_resumed")})
            # На таймауте Arena показывает предел ожидания. Разность неизвестна.
            if (row["status"] == 200 and not row["error"] and sample["handler_resumed"]
                    and row["arena_ms"] not in (None, "")):
                row["outside_ms"] = round(float(row["arena_ms"]) - row["elapsed_us"] / 1000, 3)
        yield row


def summary(rows):
    counts = Counter(r["match"] for r in rows)
    print(f"Ходов {len(rows)}, совпало {counts['ok']}, без замера {counts['missing']}, "
          f"дубликаты {counts['duplicate']}, другой этап {counts['mismatch']}", file=sys.stderr)
    for title, group in (("Ответы 200", [r for r in rows if r["status"] == 200 and not r["error"]]),
                         ("Ошибки Arena", [r for r in rows if r["status"] != 200 or r["error"]])):
        paired = [r for r in group if r["match"] == "ok"]
        print(f"{title} с замером {len(paired)} из {len(group)}", file=sys.stderr)
        for field in (*TIMES, "outside_ms"):
            scale = 1000 if field.endswith("_us") else 1
            values = sorted(r[field] / scale for r in paired if r.get(field) is not None)
            if values:
                p95 = values[math.ceil(0.95 * len(values)) - 1]
                print(f"  {field.removesuffix('_us').removesuffix('_ms')} (мс) "
                      f"p95 {p95:.3f}, максимум {values[-1]:.3f}", file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", action="append", type=Path, required=True)
    parser.add_argument("--name", default="FatTastySnakie")
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    logs = read_log(line for file in args.log for line in file.read_text(encoding="utf-8").splitlines())
    rows, seen = [], set()
    for path in args.files:
        game = json.loads(path.read_text(encoding="utf-8"))
        if game["id"] not in seen:
            rows.extend(match_turns(game, args.name, logs))
            seen.add(game["id"])
    writer = csv.DictWriter(sys.stdout, fieldnames=FIELDS)
    writer.writeheader()
    writer.writerows(rows)
    summary(rows)


if __name__ == "__main__":
    main()
