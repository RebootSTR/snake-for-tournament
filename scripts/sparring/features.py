"""Признаки хода для модели «куда пойдёт сильная змейка» (docs/sparring.md).

Поле 11×11, клетка — индекс y*11+x. Состояние — список змеек dict(id, body=[(x,y),...], health)
и множество клеток с едой. Для змейки `me` и каждого из 4 направлений считается вектор признаков.
Этот расчёт совпадает с признаками, на которых обучена модель в models/. Меняете
признаки — переобучите модель (docs/sparring.md).

Время в BFS — ходы от текущего момента. Клетка тела освобождается через free_after ходов
(сегмент i тела длины L — через L-i, хвост — через 1, повторы после еды — максимум), как
src/grid.rs в боте.
"""
import math
from collections import deque

W = H = 11
N = W * H
CENTER = (5, 5)
# Порядок направлений везде один: up, down, left, right (y растёт вверх, как в API).
DIRS = ((0, 1), (0, -1), (-1, 0), (1, 0))
DIR_NAMES = ("up", "down", "left", "right")
UNREACH = 10 ** 6

NEIGH = []
for _i in range(N):
    _x, _y = _i % W, _i // W
    NEIGH.append(tuple((_y + dy) * W + (_x + dx) for dx, dy in DIRS
                       if 0 <= _x + dx < W and 0 <= _y + dy < H))
BORDER = [1 if (i % W in (0, W - 1) or i // W in (0, H - 1)) else 0 for i in range(N)]
CDIST = [abs(i % W - CENTER[0]) + abs(i // W - CENTER[1]) for i in range(N)]

FEATURES = [
    "dead",            # стена или тело, которое не освободится к следующему ходу
    "h2h_lose",        # рядом с клеткой голова змейки длиннее нас
    "h2h_tie",         # рядом голова змейки той же длины
    "h2h_win",         # рядом голова змейки короче нас (можно съесть)
    "trap",            # простор после хода меньше нашей длины
    "space_log",       # log(1+простор)/log(122)
    "space_len",       # min(простор, 2L)/2L
    "terr_share",      # территория после хода / 121
    "terr_cap",        # min(территория, 2L)/2L
    "terr_small",      # территория меньше длины
    "enemy_terr",      # сумма территорий соперников / 121
    "enemy_trapped",   # сколько соперников с территорией меньше своей длины
    "eats",            # ход на еду
    "eats_hungry",     # eats × (1 - здоровье/100)
    "eats_short",      # eats × (мы не самые длинные)
    "food_dist",       # расстояние до ближайшей еды по проходимым клеткам / 20
    "food_dist_hungry",
    "food_dist_short",
    "food_in_terr",    # в нашей территории после хода есть еда
    "center",          # манхэттен до центра / 10
    "edge",            # клетка у стены
    "straight",        # то же направление, что прошлый ход
    "near_longer",     # 1/(1+расстояние до ближайшей головы не короче нас)
    "near_shorter",    # 1/(1+расстояние до ближайшей головы короче нас)
    "tail_dist",       # манхэттен до своего хвоста / 20
    "exits",           # свободных соседей у клетки через ход / 3
    "duel_terr",       # terr_share, если соперник один (дуэль)
    "duel_near_short", # near_shorter в дуэли
]
NF = len(FEATURES)
FI = {n: i for i, n in enumerate(FEATURES)}


def idx(c):
    return c[1] * W + c[0]


def free_after(snakes):
    fa = [0] * N
    for s in snakes:
        b = s["body"]
        L = len(b)
        for k, c in enumerate(b):
            if 0 <= c[0] < W and 0 <= c[1] < H:
                i = idx(c)
                t = L - k
                if t > fa[i]:
                    fa[i] = t
    return fa


def bfs(fa, start, start_turn):
    """Расстояния от start (мы там через start_turn ходов); клетка проходима, если освободится к приходу."""
    dist = [UNREACH] * N
    dist[start] = 0
    q = deque([start])
    while q:
        c = q.popleft()
        d = dist[c]
        lim = start_turn + d + 1
        for n in NEIGH[c]:
            if dist[n] == UNREACH and fa[n] <= lim:
                dist[n] = d + 1
                q.append(n)
    return dist


def voronoi(fa, sources, lengths):
    """sources: [(клетка, время прихода, номер змейки)]. Возвращает (count по змейкам, owner)."""
    time = [UNREACH] * N
    owner = [-1] * N
    best = [0] * N
    count = [0] * len(lengths)
    buckets = {}
    for c, t, si in sources:
        buckets.setdefault(t, []).append((c, si))
    t = min(buckets) if buckets else 0
    frontier = []
    pending = buckets.pop(t, [])
    while pending or frontier or buckets:
        # пришедшие в момент t: из frontier (t-1) и из источников с временем t
        arrivals = []
        for c in frontier:
            si = owner[c]
            if si < 0:
                continue
            for n in NEIGH[c]:
                if fa[n] <= t and (time[n] == UNREACH or time[n] == t):
                    arrivals.append((n, si))
        arrivals.extend(pending)
        nxt = []
        for n, si in arrivals:
            if time[n] == UNREACH:
                time[n] = t
                owner[n] = si
                best[n] = lengths[si]
                nxt.append(n)
            elif time[n] == t and owner[n] != si:
                if lengths[si] > best[n]:
                    owner[n] = si
                    best[n] = lengths[si]
                elif lengths[si] == best[n]:
                    owner[n] = -1
        for n in nxt:
            if owner[n] >= 0 and t > 0:
                count[owner[n]] += 1
        frontier = nxt
        t += 1
        pending = buckets.pop(t, [])
        if not frontier and not pending and buckets:
            t = min(buckets)
            pending = buckets.pop(t)
    return count, owner


def move_features(snakes, food, me_i, last_dir=None):
    """Признаки 4 ходов змейки snakes[me_i]. food — множество клеток-индексов.

    Возвращает список из 4 списков длины NF (порядок DIRS)."""
    me = snakes[me_i]
    body = me["body"]
    L = len(body)
    hx, hy = body[0]
    health = me["health"]
    hunger = 1.0 - health / 100.0
    others = [j for j in range(len(snakes)) if j != me_i]
    lengths = [len(s["body"]) for s in snakes]
    max_enemy = max((lengths[j] for j in others), default=0)
    short = 1.0 if L <= max_enemy else 0.0
    duel = 1.0 if len(others) == 1 else 0.0
    fa = free_after(snakes)
    heads = [(idx(snakes[j]["body"][0]), lengths[j]) for j in others]
    enemy_sources = [(h, 0, j) for j, (h, _) in zip(others, heads)]
    tail = idx(body[-1])
    tx, ty = body[-1]
    out = []
    for d, (dx, dy) in enumerate(DIRS):
        x, y = hx + dx, hy + dy
        f = [0.0] * NF
        if not (0 <= x < W and 0 <= y < H):
            f[FI["dead"]] = 1.0
            f[FI["center"]] = 1.0
            f[FI["edge"]] = 1.0
            f[FI["straight"]] = 1.0 if last_dir == d else 0.0
            f[FI["food_dist"]] = 1.0
            f[FI["food_dist_hungry"]] = hunger
            f[FI["food_dist_short"]] = short
            out.append(f)
            continue
        c = y * W + x
        dead = fa[c] > 1
        f[FI["dead"]] = 1.0 if dead else 0.0
        lose = tie = win = 0
        nl = ns = UNREACH
        for h, hl in heads:
            hx2, hy2 = h % W, h // W
            md = abs(hx2 - x) + abs(hy2 - y)
            if md == 1:
                if hl > L:
                    lose = 1
                elif hl == L:
                    tie = 1
                else:
                    win = 1
            if hl >= L:
                nl = min(nl, md)
            else:
                ns = min(ns, md)
        f[FI["h2h_lose"]] = lose
        f[FI["h2h_tie"]] = tie
        f[FI["h2h_win"]] = win
        f[FI["near_longer"]] = 1.0 / (1 + nl) if nl < UNREACH else 0.0
        f[FI["near_shorter"]] = 1.0 / (1 + ns) if ns < UNREACH else 0.0
        f[FI["duel_near_short"]] = duel * f[FI["near_shorter"]]
        f[FI["center"]] = CDIST[c] / 10.0
        f[FI["edge"]] = BORDER[c]
        f[FI["straight"]] = 1.0 if last_dir == d else 0.0
        f[FI["tail_dist"]] = (abs(tx - x) + abs(ty - y)) / 20.0
        eats = 1.0 if c in food else 0.0
        f[FI["eats"]] = eats
        f[FI["eats_hungry"]] = eats * hunger
        f[FI["eats_short"]] = eats * short
        if dead:
            f[FI["trap"]] = 1.0
            f[FI["terr_small"]] = 1.0
            f[FI["food_dist"]] = 1.0
            f[FI["food_dist_hungry"]] = hunger
            f[FI["food_dist_short"]] = short
            out.append(f)
            continue
        dist = bfs(fa, c, 1)
        space = 0
        fd = UNREACH
        for i in range(N):
            di = dist[i]
            if di != UNREACH:
                space += 1
                if i in food and di < fd:
                    fd = di
        fdn = min(fd, 20) / 20.0
        f[FI["food_dist"]] = fdn
        f[FI["food_dist_hungry"]] = fdn * hunger
        f[FI["food_dist_short"]] = fdn * short
        f[FI["trap"]] = 1.0 if space < L else 0.0
        f[FI["space_log"]] = math.log1p(space) / math.log(N + 1)
        f[FI["space_len"]] = min(space, 2 * L) / (2 * L)
        cnt, owner = voronoi(fa, enemy_sources + [(c, 1, me_i)], lengths)
        terr = cnt[me_i]
        f[FI["terr_share"]] = terr / N
        f[FI["duel_terr"]] = duel * terr / N
        f[FI["terr_cap"]] = min(terr, 2 * L) / (2 * L)
        f[FI["terr_small"]] = 1.0 if terr < L else 0.0
        f[FI["enemy_terr"]] = sum(cnt[j] for j in others) / N
        f[FI["enemy_trapped"]] = sum(1 for j in others if cnt[j] < lengths[j])
        f[FI["food_in_terr"]] = 1.0 if any(owner[i] == me_i for i in food) else 0.0
        ex = 0
        for n in NEIGH[c]:
            if fa[n] <= 2 and n != idx(body[0]):
                ex += 1
        f[FI["exits"]] = ex / 3.0
        out.append(f)
    return out


def dir_of(a, b):
    d = (b[0] - a[0], b[1] - a[1])
    try:
        return DIRS.index(d)
    except ValueError:
        return None
