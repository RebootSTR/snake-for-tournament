#!/usr/bin/env bash
# Серия локальных дуэлей между двумя конфигурациями бота (см. docs/bot.md).
#
#   scripts/duel.sh [игр=50]
#
# Переменные окружения:
#   A_STRATEGIES, B_STRATEGIES — стратегии змеек A и B через запятую (пусто = все)
#   A_FORECAST, B_FORECAST     — где змейка опирается на прогноз (SNAKE_FORECAST): heads, food,
#                                off; пусто — как в settings.toml
#   A_SET, B_SET               — переопределить настройки (SNAKE_SET), например
#                                A_SET="eat.length_lead=3; hunt.min_health=50"
#   A_SETTINGS, B_SETTINGS     — другой файл настроек вместо settings.toml (SNAKE_SETTINGS)
#   BIN_A, BIN_B               — бинарник змейки (по умолчанию свежая сборка). Для сравнения
#                                с прошлой версией: BIN_B=baselines/<имя> scripts/duel.sh 200
#   W, H                       — размер поля (11x11)
#   GAMETYPE                   — правила: standard, royale, constrictor, wrapped… (standard)
#   TIMEOUT                    — таймаут ответа в мс (500)
#   SEED                       — первый seed; игра i получает SEED+i (1)
#
# В конце — счёт побед и шансы A в плей-офф нашего турнира (docs/our-tournament.md):
# одиночная дуэль в 1/4 и 1/2 финала и финал до трёх побед. Ничьи при этом не считаются.
#
# Порядок A/B меняется каждую игру, но стартовые клетки CLI раздаёт случайно даже при
# одинаковом seed, поэтому результаты между запусками плавают: берите 200+ игр.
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

PORT=$PORT_A SNAKE_STRATEGIES="${A_STRATEGIES:-}" SNAKE_FORECAST="${A_FORECAST:-}" \
  SNAKE_SET="${A_SET:-}" SNAKE_SETTINGS="${A_SETTINGS:-}" RUST_LOG=warn "$BIN_A" &
PID_A=$!
PORT=$PORT_B SNAKE_STRATEGIES="${B_STRATEGIES:-}" SNAKE_FORECAST="${B_FORECAST:-}" \
  SNAKE_SET="${B_SET:-}" SNAKE_SETTINGS="${B_SETTINGS:-}" RUST_LOG=warn "$BIN_B" &
PID_B=$!
trap '{ kill $PID_A $PID_B; wait $PID_A $PID_B; } 2>/dev/null || true' EXIT

for port in "$PORT_A" "$PORT_B"; do
  for _ in $(seq 50); do
    curl -sf "http://127.0.0.1:$port/" >/dev/null && break
    sleep 0.1
  done
done

A=(-n A -u "http://127.0.0.1:$PORT_A")
B=(-n B -u "http://127.0.0.1:$PORT_B")

echo "A: $BIN_A [${A_STRATEGIES:-все}], прогноз [${A_FORECAST:-по умолчанию}], настройки [${A_SETTINGS:-settings.toml}${A_SET:+; $A_SET}]  |  B: $BIN_B [${B_STRATEGIES:-все}], прогноз [${B_FORECAST:-по умолчанию}], настройки [${B_SETTINGS:-settings.toml}${B_SET:+; $B_SET}]  |  $GAMES игр, $GAMETYPE ${W}x${H}"
for i in $(seq 1 "$GAMES"); do
  if (( i % 2 )); then snakes=("${A[@]}" "${B[@]}"); else snakes=("${B[@]}" "${A[@]}"); fi
  bin/battlesnake play -W "$W" -H "$H" -g "$GAMETYPE" -t "$TIMEOUT" -r $((SEED + i)) "${snakes[@]}" 2>&1 \
    | grep "Game completed" | sed -E 's/.*after ([0-9]+) turns\. /\1 /'
done | awk '
  { turns += $1; n++
    if ($2 == "A") a++; else if ($2 == "B") b++; else d++ }
  END {
    printf "побед A: %d, побед B: %d, ничьих: %d из %d игр\n", a, b, d, n
    if (a + b) {
      p = a / (a + b); q = 1 - p
      printf "Плей-офф по регламенту (если ничьи переигрываются):\n"
      printf "  A проходит одиночную дуэль (1/4 и 1/2 финала): %.0f%%\n", 100 * p
      printf "  A выигрывает финал до трёх побед:              %.0f%%\n", 100 * p^3 * (1 + 3*q + 6*q^2)
    }
    if (n) printf "средняя длина игры: %.0f ходов\n", turns / n
  }'
