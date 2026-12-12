// У всех наших змеек одна доска на ход, но у каждой своё решение и свои прогнозы.
export function recordEvent(game, phase, state) {
  const { frames, own } = game;
  const { turn, board, you, analysis } = state;
  own.add(you.id);
  const latest = frames.at(-1);
  const isLatest = !latest || turn >= latest.turn;
  const isEnd = phase === "end" && isLatest;
  const isPlayable = phase !== "end" && (!game.result || !isLatest);
  let insertedAt = -1;
  if (isEnd || isPlayable) {
    let index = frames.length;
    if (!isLatest) index = frames.findIndex((f) => f.turn >= turn);
    else if (turn === latest?.turn) index--;
    let frame = frames[index];
    if (frame?.turn !== turn) {
      frame = { turn, board, analyses: new Map() };
      frames.splice(index, 0, frame);
      insertedAt = index;
    } else if (phase !== "start") {
      frame.board = board;
    }
    if (phase === "move" && analysis) frame.analyses.set(you.id, analysis);
    if (isEnd) frame.analyses.clear();
  }

  // Повторный /end или поздний ход могут уточнить победителя и проверенные прогнозы.
  if (game.result || isEnd) game.result = resultOf(game);
  return { isLatest, insertedAt };
}

function actualMove(snake, next) {
  const head = next?.board.snakes.find((other) => other.id === snake.id)?.head;
  if (!head) return;
  const dx = head.x - snake.head.x;
  const dy = head.y - snake.head.y;
  if (Math.abs(dx) + Math.abs(dy) !== 1) return;
  if (dx) return dx > 0 ? "right" : "left";
  return dy > 0 ? "up" : "down";
}

export function predictions(frame, analysis, next) {
  const rows = [];
  for (const snake of frame.board.snakes) {
    const probs = analysis.forecasts[snake.id];
    if (!Array.isArray(probs)) continue;
    const best = probs.indexOf(Math.max(...probs));
    const dir = analysis.moves[best].dir;
    const actual = next?.turn === frame.turn + 1 ? actualMove(snake, next) : undefined;
    rows.push({ snake, probs, best, dir, actual });
  }
  return rows;
}

const offsets = { up: [0, 1], down: [0, -1], left: [-1, 0], right: [1, 0] };

// Группируем по клетке назначения, чтобы в общей клетке был виден каждый претендент.
export function boardMoves(board, botId, analysis, rows) {
  const { width, height, snakes } = board;
  const key = ({ x, y }) => y * width + x;
  const blocked = new Set();
  for (const snake of snakes) {
    // Последний сегмент может уйти. Сложенный хвост остаётся занят предпоследним.
    for (let i = 0; i < snake.body.length - 1; i++) blocked.add(key(snake.body[i]));
  }
  const cells = new Map();
  function add(snake, dir, probability, primary, actual) {
    const [dx, dy] = offsets[dir];
    const x = snake.head.x + dx, y = snake.head.y + dy;
    if (x < 0 || x >= width || y < 0 || y >= height) return;
    const index = key({ x, y });
    const own = snake.id === botId;
    // Погрешность модели даёт ненулевой вес даже ходу в шею. На поле его не рисуем.
    if (!own && !actual && (!probability || blocked.has(index))) return;
    if (!cells.has(index)) cells.set(index, { x, y, moves: [] });
    cells.get(index).moves.push({ id: snake.id, dx, dy, own, probability, primary, actual });
  }
  const me = snakes.find((snake) => snake.id === botId);
  if (me) add(me, analysis.decision.dir, 1, true, false);
  for (const { snake, probs, best, actual } of rows) {
    analysis.moves.forEach(({ dir }, i) => {
      add(snake, dir, probs[i], probs[i] === probs[best], dir === actual);
    });
  }
  return [...cells.values()];
}

// Несколько вариантов "usual" могут начинаться с разных направлений.
// После защитной замены у реального решения может не быть своей линии.
export function chosenRollout({ rollouts = [], decision }) {
  return rollouts.findIndex((line) => line.strategy === decision.strategy && line.first === decision.dir);
}

export function rolloutPaths(board, line, steps) {
  const paths = [];
  for (const { id, head } of board.snakes) {
    const trace = line.paths[id];
    if (!Array.isArray(trace)) continue;
    const points = trace.slice(0, steps).map(([x, y]) => ({ x, y }));
    paths.push({ id, head, points });
  }
  return paths;
}

function resultOf({ frames, own }) {
  const last = frames.at(-1);
  const survivors = last.board.snakes;
  const won = survivors.length === 1 && own.has(survivors[0].id);
  let hits = 0, checked = 0;
  for (const [index, frame] of frames.entries()) {
    for (const analysis of frame.analyses.values()) {
      for (const { dir, actual } of predictions(frame, analysis, frames[index + 1])) {
        if (!actual) continue;
        checked++;
        if (dir === actual) hits++;
      }
    }
  }
  return { won, turns: last.turn, hits, checked };
}

export function totals(games) {
  let finished = 0, wins = 0, turns = 0, hits = 0, checked = 0;
  for (const { result } of games) {
    if (!result) continue;
    finished++;
    if (result.won) wins++;
    turns += result.turns;
    hits += result.hits;
    checked += result.checked;
  }
  return { finished, wins, losses: finished - wins, turns, hits, checked };
}
