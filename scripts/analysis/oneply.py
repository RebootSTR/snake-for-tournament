"""Был ли на критических ходах ход, сохранявший территорию не меньше длины (оценка на 1 ход). Нужен games/arena/moves.tsv. См. common.py."""
import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from collections import Counter
moves = {}
for l in open(str(ROOT / "moves.tsv")):
    g, t, s, d = l.rstrip("\n").split("\t"); moves[(g, int(t))] = (s, d)
DV = {"up": (0, 1), "down": (0, -1), "left": (-1, 0), "right": (1, 0)}

def terr_after(snakes, me_id, first):
    """Территория, если мы идём в `first`, а соперники ходят одновременно с нами (честный темп)."""
    ft = free_times(snakes)
    length = {s["id"]: len(s["body"]) for s in snakes}
    best, q = {}, deque()
    for s in snakes:
        if s["id"] == me_id:
            best[first] = (1, me_id); q.append((first, 1, me_id))
        else:
            h = s["body"][0]; best[h] = (0, s["id"]); q.append((h, 0, s["id"]))
    q = deque(sorted(q, key=lambda x: x[1]))
    while q:
        c, t, sid = q.popleft()
        if best[c][1] != sid: continue
        for dx, dy in DIRS:
            n = (c[0] + dx, c[1] + dy)
            if not inside(n) or ft.get(n, 0) > t + 1: continue
            if n not in best:
                best[n] = (t + 1, sid); q.append((n, t + 1, sid))
            elif best[n][0] == t + 1 and best[n][1] not in (sid, None):
                o = best[n][1]
                if length[sid] > length[o]: best[n] = (t + 1, sid); q.append((n, t + 1, sid))
                elif length[sid] == length[o]: best[n] = (t + 1, None)
    return sum(1 for c, (t, o) in best.items() if o == me_id)

def options(f, me_id):
    al = alive(f); me = next(s for s in al if s["id"] == me_id)
    ft = free_times(al); L = len(me["body"]); h = me["body"][0]
    res = {}
    for d, (dx, dy) in DV.items():
        n = (h[0] + dx, h[1] + dy)
        if not inside(n) or ft.get(n, 0) > 1: continue
        # голова длиннее-или-равного соперника рядом с клеткой — опасно, пропускаем
        risky = any(o["id"] != me_id and len(o["body"]) >= L and abs(o["body"][0][0]-n[0]) + abs(o["body"][0][1]-n[1]) == 1 for o in al)
        if risky: continue
        res[d] = terr_after(al, me_id, n)
    return res, L

games = load()
crit = Counter(); allf = Counter(); saved = set(); deaths = 0
for g in games:
    fr = {f["turn"]: f for f in g["frames"]}
    last = next(s for s in g["frames"][-1]["snakes"] if s["id"] == g["me"])
    T = last["death"]["Turn"] if last["death"] else None
    deaths += T is not None
    # онсет тревоги по территории
    onset = None
    if T is not None:
        k = T - 1
        while k in fr and len(alive(fr[k])) >= 2:
            al = alive(fr[k]); me = next((s for s in al if s["id"] == g["me"]), None)
            if me is None or territory(al)[g["me"]] >= len(me["body"]): break
            k -= 1
        onset = k + 1
    for t, f in fr.items():
        if (g["id"], t) not in moves or len(alive(f)) < 2: continue
        if not any(s["id"] == g["me"] for s in alive(f)): continue
        critical = onset is not None and onset - 3 <= t <= onset
        if not critical and t % 5: continue  # для общего фона — каждый 5-й ход
        opts, L = options(f, g["me"])
        if not opts: continue
        ours = moves[(g["id"], t)][1]
        best = max(opts, key=opts.get)
        c = crit if critical else allf
        c["ходов"] += 1
        if ours not in opts:
            c["наш ход рискованный"] += 1; continue
        if opts[best] > opts[ours]:
            c["лучший по территории — другой ход"] += 1
            if opts[ours] < L <= opts[best]:
                c["...и он спасал: у нас < длины, у него ≥ длины"] += 1
                if critical: saved.add(g["id"])
for name, c in (("критические ходы (3 хода до начала схлопывания и сам ход)", crit), ("обычные ходы (каждый 5-й)", allf)):
    print(name)
    for k, v in c.items():
        print(f"  {k}: {v} ({100*v/c['ходов']:.0f} %)")
print(f"гибелей, где хоть на одном критическом ходу был такой спасающий ход: {len(saved)} из {deaths}")
