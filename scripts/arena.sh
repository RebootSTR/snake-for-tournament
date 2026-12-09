#!/usr/bin/env bash
# Бот на этом компьютере с публичным адресом для игр на Arena (туннель Cloudflare, без регистрации).
#
#   scripts/arena.sh
#
# Печатает адрес вида https://xxxx.trycloudflare.com — его нужно указать как URL змейки на Arena.
# Адрес новый при каждом запуске: после перезапуска поменяйте его в настройках змейки.
# Пока скрипт работает, компьютер не должен засыпать. Остановить — Ctrl+C.
#
# Что где:
#   games/arena/*.jsonl    — записанные игры (разбор: cargo run --release --bin predict -- games/arena/*.jsonl)
#   games/arena/server.log — лог бота; итоги прогноза: grep "прогноз:" games/arena/server.log
#   games/arena/tunnel.log — лог туннеля
#
# Переменные: PORT (8000), RUST_LOG (info), SNAKE_SET — дополнительные настройки (см. docs/bot.md).
set -euo pipefail
cd "$(dirname "$0")/.."

PORT=${PORT:-8000}
DIR=games/arena

# rustup из Homebrew не добавляется в PATH сам.
command -v cargo >/dev/null || PATH="/opt/homebrew/opt/rustup/bin:$PATH"
if ! command -v cloudflared >/dev/null; then
  echo "нужен cloudflared: brew install cloudflared" >&2
  exit 1
fi

cargo build --release --quiet
mkdir -p "$DIR"

PORT=$PORT RUST_LOG=${RUST_LOG:-info} SNAKE_SET="record.games_dir=$DIR${SNAKE_SET:+; $SNAKE_SET}" \
  target/release/snake-battle >>"$DIR/server.log" 2>&1 &
BOT=$!
cloudflared tunnel --no-autoupdate --url "http://127.0.0.1:$PORT" >"$DIR/tunnel.log" 2>&1 &
TUNNEL=$!
trap 'kill $BOT $TUNNEL 2>/dev/null || true' EXIT INT TERM

for _ in $(seq 50); do
  curl -sf "http://127.0.0.1:$PORT/" >/dev/null && break
  kill -0 $BOT 2>/dev/null || { echo "бот не запустился, см. $DIR/server.log" >&2; tail -3 "$DIR/server.log" >&2; exit 1; }
  sleep 0.1
done

URL=""
for _ in $(seq 60); do
  URL=$(grep -o 'https://[a-z0-9-]*\.trycloudflare\.com' "$DIR/tunnel.log" | head -1 || true)
  [[ -n "$URL" ]] && break
  sleep 1
done
if [[ -z "$URL" ]]; then
  echo "туннель не дал адрес, см. $DIR/tunnel.log" >&2
  exit 1
fi

# Новый адрес становится доступен не сразу (бывает, через минуту-две): ждём ответа через туннель.
ANSWER=""
for _ in $(seq 90); do
  ANSWER=$(curl -sf --max-time 5 "$URL/" || true)
  [[ -n "$ANSWER" ]] && break
  sleep 2
done

echo "Адрес змейки для Arena: $URL"
echo "Ответ через туннель:    ${ANSWER:-пока нет ответа, подождите минуту и проверьте: curl $URL/}"
echo "Игры пишутся в $DIR/, лог бота — $DIR/server.log. Остановить — Ctrl+C."
wait $BOT
