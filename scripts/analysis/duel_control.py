"""Дуэли по полным записям Arena. По одной строке JSON на дуэль.

python3 -I scripts/analysis/duel_control.py games/<серия>/baseline > /tmp/duels.jsonl

Контроль центра означает, что змейка первой занимает большинство клеток
центрального квадрата 3×3. При одновременном приходе выигрывает более длинная.
Для сравнения роста используем одинаковое окно в 20 ходов. Короткие эпизоды
остаются в общей статистике, но не попадают в сравнение прироста за окно.
"""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from arena_history import outcomes, OUR_NAMES
from common import free_times, inside, DIRS

CENTER = {(x, y) for x in range(4, 7) for y in range(4, 7)}
WINDOW = 20


def cells(snakes):
    """Как grid::territory, с указанием владельца каждой клетки, включая головы."""
    release = free_times(snakes)
    length = {s["id"]: len(s["body"]) for s in snakes}
    owner = {s["body"][0]: s["id"] for s in snakes}
    front = list(owner)
    turn = 0
    while front:
        turn += 1
        contenders = {}
        for x, y in front:
            for dx, dy in DIRS:
                cell = (x + dx, y + dy)
                if inside(cell) and cell not in owner and release.get(cell, 0) <= turn:
                    contenders.setdefault(cell, set()).add(owner[x, y])
        front = []
        for cell, candidates in contenders.items():
            top = max(length[s] for s in candidates)
            first = [s for s in candidates if length[s] == top]
            if len(first) == 1:
                owner[cell] = first[0]
                front.append(cell)
            else:
                owner[cell] = None
    return owner


def position(frame, ids):
    snakes = [{"id": s["ID"], "body": [(p["X"], p["Y"]) for p in s["Body"]]}
              for s in frame["Snakes"] if not s["Death"]]
    owner = cells(snakes)
    bodies = {s["id"]: s["body"] for s in snakes}
    return [{"length": len(bodies[sid]),
             "area": sum(v == sid for v in owner.values()) - 1,
             "center": sum(owner.get(c) == sid for c in CENTER),
             "wall": any(v in (0, 10) for v in bodies[sid][0])} for sid in ids]


def duel(game):
    stages, won = outcomes(game)
    if 1 not in stages:
        return None
    frames = game["frames"]
    me, = [s["ID"] for s in frames[0]["Snakes"] if s["Name"] in OUR_NAMES]
    for f in frames:
        living = [s["ID"] for s in f["Snakes"] if s["Death"] is None]
        if len(living) == 2 and me in living:
            break
    rival, = [sid for sid in living if sid != me]
    ids = (me, rival)
    t = f["Turn"]
    last = frames[-1]["Turn"]
    end = {s["ID"]: s for s in frames[-1]["Snakes"]}
    deaths = [end[sid]["Death"] for sid in ids]
    row = {"id": game["id"], "turn": t, "duration": last - t, "won": won,
           "rival": end[rival]["Name"], "deaths": [d["Cause"] if d else None for d in deaths]}
    if t >= WINDOW and sum(s["Death"] is None for s in frames[t-WINDOW]["Snakes"]) == 3:
        row["before"] = position(frames[t-WINDOW], ids)
    row["start"] = position(f, ids)
    if last > t + WINDOW:
        row["after"] = position(frames[t+WINDOW], ids)
    took_lead = [False, False]
    first_center = None
    presses = [None, None]
    for tick in range(t, last):
        pair = position(frames[tick], ids)
        for side, s in enumerate(pair):
            if s["center"] >= 5 and first_center is None:
                first_center = [tick, side]
            if s["length"] <= pair[1-side]["length"]:
                continue
            took_lead[side] = True
            if s["center"] < 5 or presses[side] is not None:
                continue
            # Первый момент за дуэль с преимуществом в длине и контролем центра.
            sample = {"turn": tick, "start": pair}
            if tick+WINDOW < last:
                sample["after"] = position(frames[tick+WINDOW], ids)
            else:
                sample["terminal"] = [d is None for d in deaths]
            presses[side] = sample
        if all(took_lead) and all(presses):
            break
    row.update(lead=took_lead, first_center=first_center, pressure=presses)
    return row


def main():
    seen = set()
    for arg in sys.argv[1:]:
        folder = Path(arg)
        for line in (folder / "results.jsonl").read_text().splitlines():
            gid = json.loads(line)["id"]
            if gid in seen:
                raise ValueError(f"Повтор игры {gid}")
            seen.add(gid)
            game = json.loads((folder / "details" / (gid + ".json")).read_text())
            if game["id"] != gid:
                raise ValueError(f"Неверная запись игры {gid}")
            row = duel(game)
            if row is not None:
                print(json.dumps(row, ensure_ascii=False))


if __name__ == "__main__":
    main()
