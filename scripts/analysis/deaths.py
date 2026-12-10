"""Кто и как убивает нашу змейку, на каком ходу. См. common.py."""
import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
games = load()
print("игр:", len(games))
rows = []
for g in games:
    last = g["frames"][-1]
    me = next(s for s in last["snakes"] if s["id"] == g["me"])
    d = me["death"]
    if d is None:
        continue
    T = d["Turn"]
    killer = d["EliminatedBy"]
    kname = g["names"].get(killer, "?")
    # длины в кадре гибели (тела мёртвых сохраняются)
    fT = next(f for f in g["frames"] if f["turn"] == T)
    L = {s["id"]: len(s["body"]) for s in fT["snakes"]}
    k_alive_after = next((s["death"] is None or s["death"]["Turn"] > T) for s in last["snakes"] if s["id"] == killer) if killer in L else None
    rows.append(dict(game=g["id"][:8], turn=T, cause=d["Cause"], killer=kname, self=(killer == g["me"]),
                     my_len=L[g["me"]], k_len=L.get(killer), k_rank=g["rank"].get(kname), k_survived=k_alive_after,
                     place=g["res"]["place"]))
from collections import Counter
print(Counter(r["cause"] for r in rows))
hc = [r for r in rows if r["cause"] == "head-collision"]
print("\nГолова в голову:", len(hc))
print("  убийца длиннее нас:", sum(r["k_len"] > r["my_len"] for r in hc),
      " равны (погибли оба):", sum(r["k_len"] == r["my_len"] for r in hc),
      " мы длиннее (?):", sum(r["k_len"] < r["my_len"] for r in hc))
print("  разница длин (убийца − мы):", Counter(r["k_len"] - r["my_len"] for r in hc).most_common())
sc = [r for r in rows if r["cause"] == "snake-collision"]
print("\nВрезались в тело соперника:", len(sc), " длина соперника − наша:", sorted(r["k_len"] - r["my_len"] for r in sc))
print("Врезались в своё тело:", sum(r["cause"] == "snake-collision" and r["self"] for r in rows), "/ self-collision:", sum(r["cause"] == "self-collision" for r in rows))
print("\nХод гибели по фазам:")
for lo, hi in ((0, 50), (50, 100), (100, 150), (150, 200), (200, 1000)):
    sub = [r for r in rows if lo <= r["turn"] < hi]
    print(f"  {lo:>3}-{hi:<4} {len(sub):>3}  причины: {dict(Counter(r['cause'] for r in sub))}")
print("\nКто убивает (топ):", Counter(r["killer"] for r in rows if not r["self"]).most_common(8))
