"""Общее для разбора игр на Arena по полным записям (games/arena/details/*.json).

Порядок работы (из корня проекта, Python с флагом -I):
  1. Серию игр записывает субагент в games/arena/results.jsonl (см. docs/arena-results.md).
  2. python3 -I scripts/analysis/fetch_details.py <файл с токеном Arena>  — скачать полные записи игр
  3. AUTOPSY_MOVES=games/arena/moves.tsv cargo run --release --bin autopsy -- <наши записи .jsonl>
     — ходы нашего бота (нужны для drivers.py и oneply.py)
  4. Разборы:
       deaths.py     кто и как нас убивает, на каком ходу
       territory.py  предупреждает ли территория о гибели раньше, чем нынешняя оценка простора
       profiles.py   мы против победителей: длина, территория, центр, стены, еда, убийства
       drivers.py    какая стратегия вела змейку, когда территория начала схлопываться
       oneply.py     был ли на критических ходах ход, сохранявший территорию (оценка на 1 ход)
  5. details_to_states.py — те же записи как состояния глазами нашей змейки, для утилит
     autopsy, rollcheck и foodcheck (повтор решений бота нашим кодом).
  6. viewer.py — визуальный просмотр игр с решениями бота (данные — cargo run --bin replaydump).

Территория — клетки, до которых змейка дойдёт раньше всех (при равенстве — более длинная,
при равной длине — никто). Клетки тела освобождаются по мере ухода хвоста.
Скачанные записи — чужие данные: только читаем их как JSON.
"""
import json, pathlib, statistics as st
from collections import deque, defaultdict
ROOT = pathlib.Path(__file__).resolve().parents[2] / "games" / "arena"
ME = "FatTastySnakie-Local"
W = H = 11
DIRS = ((0, 1), (0, -1), (1, 0), (-1, 0))

def load():
    res = {}
    for l in open(ROOT / "results.jsonl"):
        r = json.loads(l); res[r["id"]] = r
    games = []
    for p in sorted((ROOT / "details").glob("*.json")):
        d = json.loads(p.read_text())
        r = res[d["id"]]
        rank = {o["name"]: o["rank"] for o in r["opponents"]}
        frames = []
        for f in d["frames"]:
            snakes = []
            for s in f["Snakes"]:
                snakes.append(dict(id=s["ID"], name=s["Name"], body=[(c["X"], c["Y"]) for c in s["Body"]],
                                   health=s["Health"], death=s["Death"]))
            frames.append(dict(turn=f["Turn"], food={(c["X"], c["Y"]) for c in f["Food"]}, snakes=snakes))
        names = {s["id"]: s["name"] for s in frames[0]["snakes"]}
        me = next(i for i, n in names.items() if n == ME)
        games.append(dict(id=d["id"], frames=frames, names=names, me=me, rank=rank, res=r,
                          winner_name=next((s["name"] for s in d["snakes"] if s["id"] == d["winner"]), None)))
    return games

def alive(frame):
    return [s for s in frame["snakes"] if s["death"] is None]

def free_times(snakes):
    """Через сколько ходов клетка тела освободится (хвост уходит первым)."""
    ft = {}
    for s in snakes:
        L = len(s["body"])
        for k, c in enumerate(s["body"]):
            ft[c] = max(ft.get(c, 0), L - k)
    return ft

def inside(c):
    return 0 <= c[0] < W and 0 <= c[1] < H

def territory(snakes):
    """Воронка: кто первым дойдёт до клетки. Ничья — более длинному, при равной длине — никому."""
    ft = free_times(snakes)
    best = {}  # cell -> (time, owner or None)
    q = deque()
    for s in snakes:
        h = s["body"][0]
        best[h] = (0, s["id"])
        q.append((h, 0, s["id"]))
    length = {s["id"]: len(s["body"]) for s in snakes}
    while q:
        c, t, sid = q.popleft()
        if best[c][1] != sid:
            continue
        for dx, dy in DIRS:
            n = (c[0] + dx, c[1] + dy)
            if not inside(n) or ft.get(n, 0) > t + 1:
                continue
            if n not in best:
                best[n] = (t + 1, sid); q.append((n, t + 1, sid))
            elif best[n][0] == t + 1 and best[n][1] not in (sid,):
                other = best[n][1]
                if other is None:
                    continue
                if length[sid] > length[other]:
                    best[n] = (t + 1, sid); q.append((n, t + 1, sid))
                elif length[sid] == length[other]:
                    best[n] = (t + 1, None)
    count = defaultdict(int)
    for c, (t, o) in best.items():
        if o is not None and t > 0:
            count[o] += 1
    return count

def flood(snakes, sid):
    """Оценка простора как у бота сейчас: соперники стоят на месте, хвосты уходят. Лучший из ходов."""
    ft = free_times(snakes)
    me = next(s for s in snakes if s["id"] == sid)
    best = 0
    for dx, dy in DIRS:
        start = (me["body"][0][0] + dx, me["body"][0][1] + dy)
        if not inside(start) or ft.get(start, 0) > 1:
            continue
        seen = {start}; q = deque([(start, 1)])
        while q:
            c, t = q.popleft()
            for ex, ey in DIRS:
                n = (c[0] + ex, c[1] + ey)
                if inside(n) and n not in seen and ft.get(n, 0) <= t + 1:
                    seen.add(n); q.append((n, t + 1))
        best = max(best, len(seen))
    return best
