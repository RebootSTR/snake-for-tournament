"""Мы против победителей и прочих по фазам игры: длина, территория, центр, стены, еда, убийства. См. common.py."""
import os, sys; sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from collections import Counter
games = load()
PH = ((1, 50), (51, 100), (101, 150), (151, 400))
agg = defaultdict(lambda: defaultdict(list))  # group -> metric/phase -> values
eats = defaultdict(lambda: [0, 0, []])  # group -> [еды, ходов, здоровье перед едой]
kills = defaultdict(Counter)  # group -> cause -> count (убийства, совершённые группой)
longest_win = Counter()
for g in games:
    win = g["winner_name"]
    def group(s):
        if s["id"] == g["me"]: return "мы"
        if s["name"] == win: return "победитель"
        return "прочие"
    prev = {}
    for f in g["frames"]:
        al = alive(f)
        if len(al) < 2:
            continue
        terr = territory(al)
        tot = sum(terr.values()) or 1
        for s in al:
            gr = group(s); t = f["turn"]
            ph = next((p for p in PH if p[0] <= t <= p[1]), None)
            if ph is None: continue
            L = len(s["body"]); other = max(len(o["body"]) for o in al if o["id"] != s["id"])
            h = s["body"][0]
            a = agg[gr]
            a[("lead", ph)].append(L - other)
            a[("center", ph)].append(abs(h[0] - 5) + abs(h[1] - 5))
            a[("edge", ph)].append(h[0] in (0, 10) or h[1] in (0, 10))
            a[("share", ph)].append(terr[s["id"]] / tot)
            a[("health", ph)].append(s["health"])
            e = eats[gr]; e[1] += 1
            if t > 0 and s["health"] == 100 and s["id"] in prev:
                e[0] += 1; e[2].append(prev[s["id"]])
            prev[s["id"]] = s["health"]
        if f["turn"] in (50, 100):
            lens = {s["name"]: len(s["body"]) for s in al}
            top = max(lens.values())
            if list(lens.values()).count(top) == 1:
                longest = max(lens, key=lens.get)
                longest_win[(f["turn"], longest == win)] += 1
    last = g["frames"][-1]
    for s in last["snakes"]:
        d = s["death"]
        if d and d["EliminatedBy"] and d["EliminatedBy"] != s["id"]:
            killer = next(x for x in last["snakes"] if x["id"] == d["EliminatedBy"])
            kills[group(killer)][d["Cause"]] += 1
n_games = {gr: 0 for gr in ("мы", "победитель", "прочие")}
for g in games:
    for s in g["frames"][0]["snakes"]:
        n_games["мы" if s["id"] == g["me"] else "победитель" if s["name"] == g["winner_name"] else "прочие"] += 1
groups = ("мы", "победитель", "прочие")
def show(metric, title, fmt="{:.1f}", f=st.mean):
    print(title)
    print("  ходы       " + "  ".join(f"{g:>11}" for g in groups))
    for ph in PH:
        vals = []
        for gr in groups:
            v = agg[gr][(metric, ph)]
            vals.append(fmt.format(f(v)) if v else "—")
        print(f"  {ph[0]:>3}–{ph[1]:<4}  " + "  ".join(f"{x:>11}" for x in vals))
show("lead", "Длина минус длина самой длинной соседки (средняя):")
show("share", "Доля территории (средняя):", "{:.0%}")
show("center", "Расстояние головы от центра (среднее, клеток):")
show("edge", "Голова у стены (доля ходов):", "{:.0%}")
show("health", "Здоровье (среднее):", "{:.0f}")
print("\nЕда:")
for gr in groups:
    e = eats[gr]
    print(f"  {gr:>10}: {100*e[0]/e[1]:.1f} еды на 100 ходов, здоровье перед едой: медиана {st.median(e[2]):.0f}")
print("\nУбийства на одну змейку-игру (кто кого убил):")
for gr in groups:
    k = kills[gr]; n = n_games[gr]
    print(f"  {gr:>10}: голова в голову {k['head-collision']/n:.2f}, в их тело врезались {k['snake-collision']/n:.2f}  (змейко-игр {n})")
print("\nСамая длинная змейка выигрывает игру:")
for t in (50, 100):
    w, l = longest_win[(t, True)], longest_win[(t, False)]
    print(f"  на ходе {t}: в {w} из {w+l} ({100*w/max(w+l,1):.0f} %)")
