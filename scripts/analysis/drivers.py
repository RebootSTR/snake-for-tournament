"""Какая стратегия вела змейку, когда территория начала схлопываться. Нужен games/arena/moves.tsv от autopsy. См. common.py."""
import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from collections import Counter
moves = {}
for l in open(str(ROOT / "moves.tsv")):
    g, t, s, d = l.rstrip("\n").split("\t"); moves[(g, int(t))] = (s, d)
DV = {"up": (0, 1), "down": (0, -1), "left": (-1, 0), "right": (1, 0)}
games = load()
agree = total = 0
onset_drivers, window_drivers = Counter(), Counter()
dshare = defaultdict(list)
for g in games:
    heads, shares = {}, {}
    for f in g["frames"]:
        me = next(s for s in f["snakes"] if s["id"] == g["me"])
        heads[f["turn"]] = me["body"][0]
        al = alive(f)
        if me["death"] is None and len(al) >= 2:
            terr = territory(al); tot = sum(terr.values()) or 1
            shares[f["turn"]] = (terr[g["me"]], len(me["body"]), terr[g["me"]] / tot)
    for t in shares:
        if (g["id"], t) in moves and t + 1 in heads:
            s, d = moves[(g["id"], t)]
            a = (heads[t + 1][0] - heads[t][0], heads[t + 1][1] - heads[t][1])
            total += 1; agree += DV[d] == a
            if t + 5 in shares:
                dshare[s].append(shares[t + 5][2] - shares[t][2])
    last = next(s for s in g["frames"][-1]["snakes"] if s["id"] == g["me"])
    if last["death"] is None: continue
    T = last["death"]["Turn"]
    k = T - 1
    while k in shares and shares[k][0] < shares[k][1]:
        k -= 1
    onset = k + 1  # первый ход непрерывной тревоги
    for t in range(onset - 3, onset + 1):
        if (g["id"], t) in moves: onset_drivers[moves[(g["id"], t)][0]] += 1
    for t in range(T - 10, T - 3):
        if (g["id"], t) in moves: window_drivers[moves[(g["id"], t)][0]] += 1
print(f"Повтор нашим кодом совпал с ходами на Arena: {agree} из {total} ({100*agree/total:.1f} %)")
def pct(c):
    n = sum(c.values()); return ", ".join(f"{k} {100*v/n:.0f} %" for k, v in c.most_common())
print("Кто вёл змейку, когда территория начала схлопываться (3 хода до начала тревоги и сам ход):", pct(onset_drivers))
print("Кто вёл змейку за 4–10 ходов до гибели:", pct(window_drivers))
print("Изменение доли территории за 5 ходов после хода стратегии (среднее, п. п.):")
for s, v in sorted(dshare.items()):
    print(f"  {s:<8} {100*st.mean(v):+.1f}  (ходов {len(v)})")
