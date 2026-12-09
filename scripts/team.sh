#!/usr/bin/env bash
# Серия локальных игр 2 на 2 в формате нашего турнира (см. docs/our-tournament.md):
# четыре змейки на поле, две с конфигурацией A и две с конфигурацией B. Очки как в турнире:
# 1-е место — 2, 2-е — 1, 3-е и 4-е — 0.
#
#   scripts/team.sh [игр=50]
#
# Переменные окружения те же, что у scripts/duel.sh:
#   A_STRATEGIES, B_STRATEGIES, A_FORECAST, B_FORECAST, A_SET, B_SET, A_SETTINGS, B_SETTINGS,
#   BIN_A, BIN_B, W, H, GAMETYPE, TIMEOUT, SEED, PORT_A, PORT_B
# и ещё:
#   A_TEAM, B_TEAM — список команды для змеек A и B (SNAKE_TEAM). По умолчанию "A1,A2" и "B1,B2":
#                    змейки знают своего напарника, как в турнире. Пустое значение (A_TEAM=)
#                    отключает напарников: змейка считает всех соперниками.
#   OUT            — папка, куда сохранить игры (.jsonl) для разбора. По умолчанию игры удаляются.
#
# Место змейки — по ходу, на котором она выбыла. Если несколько змеек выбыли на одном ходу,
# выше та, что длиннее. При равной длине рассчитываем на худшее: все получают худшее
# из общих мест (две последние змейки одной длины столкнулись головами — обе вторые, по 1 очку).
# Как такие случаи считает организатор, не известно.
set -euo pipefail
cd "$(dirname "$0")/.."

GAMES=${1:-50}
W=${W:-11}
H=${H:-11}
GAMETYPE=${GAMETYPE:-standard}
TIMEOUT=${TIMEOUT:-500}
SEED=${SEED:-1}
PORT_A=${PORT_A:-8100}
PORT_B=${PORT_B:-8101}

# rustup из Homebrew не добавляется в PATH сам.
command -v cargo >/dev/null || PATH="/opt/homebrew/opt/rustup/bin:$PATH"

cargo build --release --quiet
BIN_A=${BIN_A:-target/release/snake-battle}
BIN_B=${BIN_B:-target/release/snake-battle}

if [[ -n "${OUT:-}" ]]; then
  mkdir -p "$OUT"
  DIR=$OUT
else
  DIR=$(mktemp -d)
fi

A_TEAM=${A_TEAM-A1,A2}
B_TEAM=${B_TEAM-B1,B2}

PORT=$PORT_A SNAKE_STRATEGIES="${A_STRATEGIES:-}" SNAKE_TEAM="$A_TEAM" SNAKE_FORECAST="${A_FORECAST:-}" \
  SNAKE_SET="${A_SET:-}" SNAKE_SETTINGS="${A_SETTINGS:-}" RUST_LOG=warn "$BIN_A" &
PID_A=$!
PORT=$PORT_B SNAKE_STRATEGIES="${B_STRATEGIES:-}" SNAKE_TEAM="$B_TEAM" SNAKE_FORECAST="${B_FORECAST:-}" \
  SNAKE_SET="${B_SET:-}" SNAKE_SETTINGS="${B_SETTINGS:-}" RUST_LOG=warn "$BIN_B" &
PID_B=$!
cleanup() {
  { kill "$PID_A" "$PID_B"; wait "$PID_A" "$PID_B"; } 2>/dev/null || true
  [[ -n "${OUT:-}" ]] || rm -rf "$DIR"
}
trap cleanup EXIT

for port in "$PORT_A" "$PORT_B"; do
  for _ in $(seq 50); do
    curl -sf "http://127.0.0.1:$port/" >/dev/null && break
    sleep 0.1
  done
done

A1=(-n A1 -u "http://127.0.0.1:$PORT_A")
A2=(-n A2 -u "http://127.0.0.1:$PORT_A")
B1=(-n B1 -u "http://127.0.0.1:$PORT_B")
B2=(-n B2 -u "http://127.0.0.1:$PORT_B")

echo "A: $BIN_A [${A_STRATEGIES:-все}] ×2, команда [${A_TEAM:-нет}], прогноз [${A_FORECAST:-по умолчанию}], настройки [${A_SETTINGS:-settings.toml}${A_SET:+; $A_SET}]  |  B: $BIN_B [${B_STRATEGIES:-все}] ×2, команда [${B_TEAM:-нет}], прогноз [${B_FORECAST:-по умолчанию}], настройки [${B_SETTINGS:-settings.toml}${B_SET:+; $B_SET}]  |  $GAMES игр, $GAMETYPE ${W}x${H}"
for i in $(seq 1 "$GAMES"); do
  if (( i % 2 )); then snakes=("${A1[@]}" "${B1[@]}" "${A2[@]}" "${B2[@]}")
  else snakes=("${B1[@]}" "${A1[@]}" "${B2[@]}" "${A2[@]}"); fi
  bin/battlesnake play -W "$W" -H "$H" -g "$GAMETYPE" -t "$TIMEOUT" -r $((SEED + i)) "${snakes[@]}" \
    -o "$DIR/game-$i.jsonl" >/dev/null 2>&1
done

python3 -I - "$DIR" <<'PY'
import json, sys
from collections import Counter
from pathlib import Path

POINTS = [2, 1, 0, 0]
games = sorted(Path(sys.argv[1]).glob("game-*.jsonl"))
places = {"A": Counter(), "B": Counter()}  # сколько раз змейка команды заняла место
snake_pts = {"A": Counter(), "B": Counter()}  # сколько раз змейка получила 0, 1 или 2 очка
team_pts = {"A": 0, "B": 0}  # очки команды за все игры
both_top = Counter()  # игры, где обе змейки команды заняли 1-е и 2-е места
turns = 0
for path in games:
    rows = [json.loads(line) for line in path.open()]
    snaps = [r for r in rows if "turn" in r]
    # (ход выбывания, длина) по последнему ходу, на котором змейка была на поле
    rank = {}
    for r in snaps:
        for s in r["board"]["snakes"]:
            rank[s["name"]] = (r["turn"], s["length"])
    turns += snaps[-1]["turn"]
    order = sorted(rank, key=lambda n: rank[n], reverse=True)
    got = {}
    i = 0
    while i < len(order):
        j = i
        while j < len(order) and rank[order[j]] == rank[order[i]]:
            j += 1
        # равные по ходу и длине получают худшее из общих мест
        for n in order[i:j]:
            got[n] = POINTS[j - 1]
            places[n[0]][j] += 1
        i = j
    for t in "AB":
        mine = [v for n, v in got.items() if n[0] == t]
        for v in mine:
            snake_pts[t][v] += 1
        team_pts[t] += sum(mine)
        both_top[t] += sum(mine) == 3

n = len(games)
if not n:
    sys.exit("нет сыгранных игр")


def num(x):
    return f"{x:.2f}".replace(".", ",")


def pct(x):
    return f"{100 * x:.0f}%"


def stage(t):
    """Распределение очков змейки за 4 тура, если каждая игра как в этой серии."""
    per_game = {k: v / (2 * n) for k, v in snake_pts[t].items()}
    dist = {0: 1.0}
    for _ in range(4):
        nxt = Counter()
        for s, ps in dist.items():
            for k, pk in per_game.items():
                nxt[s + k] += ps * pk
        dist = nxt
    return dist


def at_least(dist, k):
    return sum(v for s, v in dist.items() if s >= k)


rows = [("", "A", "B")]
for p in range(1, 5):
    rows.append((f"{p}-е место ({POINTS[p - 1]} очк.)", *(pct(places[t][p] / (2 * n)) for t in "AB")))
rows.append(("очков у змейки за 4 тура (из 8)", *(num(4 * team_pts[t] / (2 * n)) for t in "AB")))
for k in (4, 5, 6):
    rows.append((f"  шанс набрать за 4 тура {k}+", *(pct(at_least(stage(t), k)) for t in "AB")))
rows.append(("очков команде за игру (из 3)", *(num(team_pts[t] / n) for t in "AB")))
rows.append(("команда взяла 1-е и 2-е места", *(pct(both_top[t] / n) for t in "AB")))

print("Групповой этап по регламенту: 1-е место — 2 очка, 2-е — 1, 3-е и 4-е — 0.")
print("В среднем змейка набирает за 4 тура 3 очка, в плей-офф выходят 8 из 28.")
for label, a, b in rows:
    print(f"{label:<34}{a:>7}{b:>7}")
print(f"средняя длина игры: {turns / n:.0f} ходов")
PY
