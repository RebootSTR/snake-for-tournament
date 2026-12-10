"""Предупреждает ли территория о гибели раньше, чем нынешняя оценка простора. См. common.py."""
import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from collections import Counter
games = load()
leads_t, leads_f = [], []
alarm_stats = {"terr": [0, 0], "flood": [0, 0]}  # [кадров с тревогой, из них гибель в ближайшие 10 ходов]
frames_total = 0
terr_hist = defaultdict(list)  # k ходов до гибели -> территория/длина
flood_hist = defaultdict(list)
for g in games:
    last = g["frames"][-1]
    me_last = next(s for s in last["snakes"] if s["id"] == g["me"])
    T = me_last["death"]["Turn"] if me_last["death"] else None
    per_turn = {}
    for f in g["frames"]:
        al = alive(f)
        if not any(s["id"] == g["me"] for s in al) or len(al) < 2:
            continue
        me = next(s for s in al if s["id"] == g["me"])
        terr = territory(al)[g["me"]]
        fl = flood(al, g["me"])
        L = len(me["body"])
        per_turn[f["turn"]] = (terr, fl, L)
        frames_total += 1
        dies_soon = T is not None and T - f["turn"] <= 10
        if terr < L:
            alarm_stats["terr"][0] += 1; alarm_stats["terr"][1] += dies_soon
        if fl < L:
            alarm_stats["flood"][0] += 1; alarm_stats["flood"][1] += dies_soon
        if T is not None and 1 <= T - f["turn"] <= 15:
            terr_hist[T - f["turn"]].append(terr / L)
            flood_hist[T - f["turn"]].append(fl / L)
    if T is None:
        continue
    def lead(idx):
        k = 0
        while (T - k - 1) in per_turn and per_turn[T - k - 1][idx] < per_turn[T - k - 1][2]:
            k += 1
        return k
    leads_t.append(lead(0)); leads_f.append(lead(1))

def dist(v):
    v = sorted(v); n = len(v)
    return f"медиана {v[n//2]}, ≥3 хода: {sum(x>=3 for x in v)}, ≥5: {sum(x>=5 for x in v)}, 0: {sum(x==0 for x in v)} из {n}"
print("За сколько ходов до гибели тревога горит непрерывно (меньше клеток, чем длина):")
print("  территория:", dist(leads_t))
print("  простор (как у бота):", dist(leads_f))
print(f"\nКадров с нашей змейкой: {frames_total}")
for k, (a, hit) in alarm_stats.items():
    print(f"  тревога «{k}»: в {a} кадрах ({100*a/frames_total:.0f} %), из них гибель в ближайшие 10 ходов: {hit} ({100*hit/max(a,1):.0f} %)")
print("\nСредняя доля (клеток / длина) за k ходов до гибели:")
print("  k   территория  простор")
for k in range(15, 0, -1):
    print(f"  {k:>2}  {st.median(terr_hist[k]):>8.2f}  {st.median(flood_hist[k]):>8.2f}")
