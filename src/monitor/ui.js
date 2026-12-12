import { boardMoves, chosenRollout, predictions, recordEvent, rolloutPaths, totals } from "./game.mjs";

const byId = (id) => document.getElementById(id);
const login = byId("login");
const password = byId("password");
const enter = byId("enter");
const notice = byId("notice");
const appearanceEditor = byId("appearance-editor");
const appearanceForm = byId("appearance-form");
const appearanceFields = byId("appearance-fields");
const appearanceColor = byId("appearance-color");
const appearancePicker = byId("appearance-picker");
const appearanceHead = byId("appearance-head");
const appearanceTail = byId("appearance-tail");
const appearanceStatus = byId("appearance-status");
const hexColor = /^#[0-9a-f]{6}$/i;
const gameTimeoutMs = 3000;
const games = new Map();
const dirtyGames = new Set();
const palette = ["#bbf181", "#73d9ed", "#f7ba77", "#bdaaff", "#f59fb8", "#84a9ff"];
const theme = getComputedStyle(document.documentElement);
const boardColor = theme.getPropertyValue("--board").trim();
const gridColor = theme.getPropertyValue("--grid").trim();
const foodColor = theme.getPropertyValue("--food").trim();
const hazardColor = theme.getPropertyValue("--hazard").trim();
const actualColor = theme.getPropertyValue("--text").trim();
let connection;

login.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (connection) return;

  const controller = new AbortController();
  const session = { controller, password: password.value, appearanceRequested: false };
  connection = session;
  enter.disabled = true;
  showNotice("Подключаемся…");

  try {
    const response = await fetch("/monitor/live", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ password: session.password }),
      cache: "no-store",
      signal: controller.signal,
    });
    if (response.status === 401) {
      showNotice("Неверный пароль.");
      return;
    }
    if (response.status === 409) {
      showNotice("Панель уже открыта. Освободите подключение и повторите вход.");
      return;
    }
    if (!response.ok || !response.body) {
      showNotice("Панель недоступна. Попробуйте ещё раз.");
      return;
    }

    password.value = "";
    showNotice("");
    showDashboard(true);
    await readEvents(response.body);
    showNotice("Поток закрыт. Подключитесь снова, чтобы видеть новые ходы.");
  } catch {
    showNotice(controller.signal.aborted ? "" : "Связь с сервером потеряна. Попробуйте ещё раз.");
  } finally {
    controller.abort();
    connection = undefined;
    enter.disabled = false;
    appearanceEditor.open = false;
    appearanceFields.disabled = true;
    appearanceForm.reset();
    showAppearanceStatus("");
    for (const game of games.values()) {
      if (game.timer === undefined) continue;
      stopGameTimer(game);
      setGameStatus(game, "Нет связи");
    }
    showDashboard(false);
  }
});

byId("leave").addEventListener("click", () => connection?.controller.abort());
window.addEventListener("pagehide", () => connection?.controller.abort());

appearanceEditor.addEventListener("toggle", () => {
  if (appearanceEditor.open && connection && !connection.appearanceRequested) {
    connection.appearanceRequested = true;
    void loadAppearance(connection);
  }
});

appearancePicker.addEventListener("input", () => { appearanceColor.value = appearancePicker.value; });
appearanceColor.addEventListener("input", () => {
  if (hexColor.test(appearanceColor.value)) appearancePicker.value = appearanceColor.value;
});
appearanceForm.addEventListener("input", () => showAppearanceStatus(""));

appearanceForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const session = connection;
  if (!session || appearanceFields.disabled) return;

  appearanceFields.disabled = true;
  showAppearanceStatus("Сохраняем…");
  try {
    const response = await fetch("/monitor/appearance", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        password: session.password,
        appearance: {
          color: appearanceColor.value,
          head: appearanceHead.value.trim(),
          tail: appearanceTail.value.trim(),
        },
      }),
      signal: session.controller.signal,
    });
    const result = await response.json().catch(() => null);
    if (connection !== session) return;
    if (response.status === 401) {
      showAppearanceStatus("Войдите в панель снова.", true);
    } else if (response.ok && result) {
      setAppearanceFields(result);
      showAppearanceStatus("Сохранено. Arena загрузит внешний вид перед следующей игрой.");
    } else {
      showAppearanceStatus(result?.error ?? "Не удалось сохранить внешний вид.", true);
    }
  } catch {
    if (connection === session) showAppearanceStatus("Связь с сервером потеряна.", true);
  } finally {
    if (connection === session) appearanceFields.disabled = false;
  }
});

// Фрагмент остаётся в адресе для закладки. Навигационный HTTP-запрос его не передаёт.
const linkedPassword = new URLSearchParams(window.location.hash.slice(1)).get("password");
if (linkedPassword) {
  password.value = linkedPassword;
  login.requestSubmit();
}

function showNotice(message) {
  notice.textContent = message;
  notice.hidden = !message;
}

function showDashboard(connected) {
  byId("gate").hidden = connected;
  byId("dashboard").hidden = !connected && games.size === 0;
  appearanceEditor.hidden = !connected;
  byId("session").hidden = !connected;
  (connected ? byId("leave") : password).focus();
}

function showAppearanceStatus(message, error = false) {
  appearanceStatus.textContent = message;
  appearanceStatus.hidden = !message;
  appearanceStatus.classList.toggle("error", error);
}

function setAppearanceFields({ color, head, tail }) {
  appearanceColor.value = color;
  if (hexColor.test(color)) appearancePicker.value = color;
  appearanceHead.value = head;
  appearanceTail.value = tail;
}

async function loadAppearance(session) {
  showAppearanceStatus("Загружаем внешний вид…");
  try {
    const response = await fetch("/", { cache: "no-store", signal: session.controller.signal });
    if (!response.ok) throw new Error();
    const appearance = await response.json();
    if (connection !== session) return;
    setAppearanceFields(appearance);
    appearanceFields.disabled = false;
    showAppearanceStatus("");
  } catch {
    if (connection !== session) return;
    session.appearanceRequested = false;
    showAppearanceStatus("Не удалось загрузить внешний вид. Закройте и снова откройте раздел.", true);
  }
}

async function readEvents(body) {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let pending = "";
  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) return;
      pending += decoder.decode(value, { stream: true }).replaceAll("\r", "\n");
      let boundary;
      while ((boundary = pending.indexOf("\n\n")) !== -1) {
        const message = pending.slice(0, boundary);
        pending = pending.slice(boundary + 2);
        // SSE comments keep the connection open. Only game events carry JSON.
        const lines = message.split("\n");
        const phase = lines.find((line) => line.startsWith("event: "))?.slice(7);
        if (!phase) continue;
        const raw = lines.filter((line) => line.startsWith("data: ")).map((line) => line.slice(6));
        updateGame(phase, JSON.parse(raw.join("\n")));
      }
    }
  } finally {
    reader.releaseLock();
  }
}

function updateGame(phase, state) {
  if (phase !== "start" && phase !== "move" && phase !== "end") return;

  const match = games.get(state.game.id) ?? createGame(state);
  const { isLatest, insertedAt } = recordEvent(match, phase, state);
  if (insertedAt !== -1) updateTimeline(match, insertedAt);
  if (match.result) {
    stopGameTimer(match);
    const { won } = match.result;
    setGameStatus(match, won ? "Победа" : "Проигрыш", won ? "win" : "loss");
    renderTotals();
  } else if (isLatest) {
    stopGameTimer(match);
    setGameStatus(match, "В игре");
    match.timer = setTimeout(() => {
      match.timer = undefined;
      setGameStatus(match, "Проигрыш", "loss");
    }, gameTimeoutMs);
  }
  scheduleRender(match);
}

function updateTimeline({ frames, timeline }, index) {
  const following = timeline.value === timeline.max;
  const selected = timeline.valueAsNumber;
  timeline.max = frames.length - 1;
  timeline.disabled = frames.length === 1;
  if (following) timeline.value = timeline.max;
  else if (index <= selected) timeline.value = selected + 1;
}

function scheduleRender(match) {
  const schedulePaint = dirtyGames.size === 0;
  dirtyGames.add(match);
  if (schedulePaint) {
    requestAnimationFrame(() => {
      for (const game of dirtyGames) renderGame(game);
      dirtyGames.clear();
    });
  }
}

function stopGameTimer(game) {
  clearTimeout(game.timer);
  game.timer = undefined;
}

function setGameStatus(game, message, result) {
  if (game.status.textContent === message) return;
  game.status.textContent = message;
  if (result) game.status.dataset.result = result;
  else delete game.status.dataset.result;
}

function createGame(state) {
  const card = byId("game-template").content.firstElementChild.cloneNode(true);
  const title = card.querySelector(".match-title");
  const id = state.game.id;
  title.textContent = `Матч ${id.slice(0, 12)}`;
  title.title = id;
  const { source, ruleset } = state.game;
  card.querySelector(".match-meta").textContent = [
    ruleset?.name,
    source,
    `${state.board.width} × ${state.board.height}`,
  ].filter(Boolean).join(" · ");

  // A match may reference this server through several snakes. Keep one card per game.
  const game = {
    frames: [],
    own: new Set(),
    result: undefined,
    bot: state.you.id,
    analysis: card.querySelector(".analysis"),
    perspective: card.querySelector(".perspective"),
    views: card.querySelector(".views"),
    rollout: card.querySelector(".rollout"),
    variant: card.querySelector(".variant"),
    final: card.querySelector(".final"),
    timer: undefined,
    colors: new Map([[state.you.id, palette[0]]]),
    canvas: card.querySelector("canvas"),
    timeline: card.querySelector(".timeline"),
    roster: card.querySelector(".roster"),
    status: card.querySelector(".match-status"),
    turn: card.querySelector(".turn"),
  };
  game.timeline.addEventListener("input", () => scheduleRender(game));
  game.perspective.addEventListener("change", () => {
    game.bot = game.perspective.value;
    scheduleRender(game);
  });
  for (const button of game.views.querySelectorAll("button")) {
    button.addEventListener("click", () => {
      game.view = button.dataset.view;
      scheduleRender(game);
    });
  }
  game.variant.addEventListener("change", () => {
    game.steps = undefined;
    scheduleRender(game);
  });
  for (const [selector, delta] of [[".earlier", -1], [".later", 1]]) {
    game.rollout.querySelector(selector).addEventListener("click", () => {
      game.steps += delta;
      scheduleRender(game);
    });
  }
  game.final.querySelector(".last-move").addEventListener("click", () => {
    game.timeline.value = game.frames.findLastIndex((frame) => frame.analyses.size);
    scheduleRender(game);
  });
  games.set(id, game);
  byId("games").append(card);
  updateCount();
  return game;
}

function updateCount() {
  byId("game-count").textContent = games.size;
  byId("empty").hidden = games.size > 0;
}

const arrows = { up: "↑", down: "↓", left: "←", right: "→" };
const directionsRu = { up: "Вверх", down: "Вниз", left: "Влево", right: "Вправо" };
const risks = {
  Safe: "Нет",
  AllyRisk: "Напарник",
  HeadDraw: "Равная длина",
  HeadLoss: "Длиннее нас",
  Death: "Стена / тело",
};
const decimal = new Intl.NumberFormat("ru", { maximumFractionDigits: 1 });
const milliseconds = new Intl.NumberFormat("ru", { maximumFractionDigits: 2 });
const ms = (us) => `${milliseconds.format(us / 1000)} мс`;

function renderTotals() {
  const { finished, wins, losses, turns, hits, checked } = totals(games.values());
  byId("results").hidden = !finished;
  if (!finished) return;
  byId("finished").textContent = finished;
  byId("wins").textContent = wins;
  byId("losses").textContent = losses;
  byId("win-rate").textContent = `${decimal.format(100 * wins / finished)} %`;
  byId("avg-turns").textContent = decimal.format(turns / finished);
  byId("accuracy").textContent = checked ? `${decimal.format(100 * hits / checked)} %` : "—";
  byId("prediction-count").textContent = checked ? `Угадано ходов других змеек — ${hits} из ${checked}.` : "";
}

function tableRow(values, tag = "td") {
  const row = document.createElement("tr");
  for (const value of values) {
    const cell = document.createElement(tag);
    cell.textContent = value;
    row.append(cell);
  }
  return row;
}

function renderRollout(game, board, id, bot) {
  const { views, variant, rollout } = game;
  const lines = bot.rollouts ?? [];
  const chosen = chosenRollout(bot);
  views.hidden = !lines.length;
  if (game.lastAnalysis !== bot) {
    game.lastAnalysis = bot;
    game.steps = undefined;
    variant.replaceChildren(...lines.map((line, index) => {
      const label = `${line.strategy} ${arrows[line.first]}`;
      return new Option(index === chosen ? `✓ ${label}` : label, index);
    }));
    variant.selectedIndex = Math.max(0, chosen);
  }
  const show = lines.length > 0 && (game.view ? game.view === "rollout" : chosen >= 0);
  for (const button of views.querySelectorAll("button")) {
    button.setAttribute("aria-pressed", (button.dataset.view === "rollout") === show);
  }
  rollout.hidden = !show;
  game.analysis.querySelector(".legend").hidden = show;
  if (!show) return;

  const line = lines[variant.selectedIndex];
  const depth = line.paths[id].length;
  game.steps = Math.max(1, Math.min(game.steps ?? depth, depth));
  rollout.querySelector(".depth").textContent = `${game.steps} / ${depth}`;
  rollout.querySelector(".earlier").disabled = game.steps === 1;
  rollout.querySelector(".later").disabled = game.steps === depth;
  const outcome = rollout.querySelector(".outcome");
  const label = variant.selectedIndex === chosen ? "Выбор бота" : "Альтернатива";
  const result = line.died_at ? `гибель на шаге ${line.died_at}` : `оценка ${decimal.format(line.score)}`;
  outcome.textContent = `${label} · ${result}`;
  outcome.classList.toggle("died", !!line.died_at);
  return rolloutPaths(board, line, game.steps);
}

function renderAnalysis(game, frame, next) {
  const { analysis: panel, perspective, final, result } = game;
  const { analyses, board } = frame;
  final.hidden = !result || !!next || !game.frames.some((f) => f.analyses.size);
  if (!final.hidden) {
    final.querySelector(".game-hits").textContent = result.checked ?
      `Угадано ${result.hits} из ${result.checked}` : "";
  }
  panel.hidden = !analyses.size;
  if (panel.hidden) return;

  const id = analyses.has(game.bot) ? game.bot : analyses.keys().next().value;
  const bot = analyses.get(id);
  const { decision, moves, predict_us, compute_us, elapsed_us, budget_ms, revision } = bot;
  perspective.hidden = game.own.size === 1;
  if (!perspective.hidden) {
    const options = board.snakes.filter((s) => analyses.has(s.id))
      .map((s) => new Option(`Бот · ${s.name || s.id} · ${s.id.slice(0, 6)}`, s.id));
    perspective.replaceChildren(...options);
    perspective.value = id;
  }
  const action = panel.querySelector(".action");
  panel.style.setProperty("--bot", game.colors.get(id));
  action.textContent = `Бот ${arrows[decision.dir]} ${directionsRu[decision.dir]} · ${decision.strategy}`;
  const elapsed = panel.querySelector(".elapsed");
  elapsed.textContent = `${milliseconds.format(elapsed_us / 1000)} / ${budget_ms} мс`;
  elapsed.classList.toggle("over", elapsed_us > budget_ms * 1000);
  panel.querySelector(".timing").textContent =
    `Приоритет ${decision.priority} · ревизия ${revision}\nРасчёт ${ms(compute_us)}, из них прогноз ${ms(predict_us)}`;
  panel.querySelector(".risks tbody").replaceChildren(...moves.map((move) => {
    const row = tableRow([arrows[move.dir], risks[move.danger], move.space, move.eats ? "Да" : "—"]);
    if (move.dir === decision.dir) row.classList.add("selected");
    return row;
  }));

  const rows = predictions(frame, bot, next);
  panel.querySelector(".actual").hidden = !rows.some(({ actual }) => actual);
  const table = panel.querySelector(".forecasts");
  table.hidden = !rows.length;
  table.tHead.replaceChildren(tableRow(["Прогноз", ...moves.map((m) => arrows[m.dir]), "Факт"], "th"));
  table.tBodies[0].replaceChildren(...rows.map(({ snake, probs, best, dir, actual }) => {
    const name = snake.name || snake.id;
    const row = tableRow([name, ...probs.map((p) => `${Math.round(p * 100)}%`), arrows[actual] ?? "—"]);
    row.cells[0].style.color = game.colors.get(snake.id);
    row.cells[0].title = name;
    row.cells[1 + best].classList.add("selected");
    if (actual) row.lastElementChild.className = actual === dir ? "hit" : "miss";
    return row;
  }));
  const paths = renderRollout(game, board, id, bot);
  return paths ? { paths } : { targets: boardMoves(board, id, bot, rows) };
}

function renderGame(game) {
  const index = game.timeline.valueAsNumber;
  const frame = game.frames[index];
  const { board, turn } = frame;
  const lastTurn = game.frames.at(-1).turn;
  const snakes = board.snakes ?? [];
  const turnLabel = turn === lastTurn ? `Ход ${turn}` : `Ход ${turn} из ${lastTurn}`;
  game.turn.textContent = turnLabel;
  game.timeline.setAttribute("aria-valuetext", turnLabel);
  game.canvas.setAttribute("aria-label", `Поле ${board.width} на ${board.height}, ход ${turn}`);
  const rows = snakes.map((snake) => {
    if (!game.colors.has(snake.id)) {
      game.colors.set(snake.id, palette[game.colors.size % palette.length]);
    }
    const row = byId("snake-template").content.firstElementChild.cloneNode(true);
    row.querySelector(".snake-color").style.backgroundColor = game.colors.get(snake.id);
    row.querySelector(".snake-name").textContent = snake.name || snake.id;
    row.querySelector(".own").hidden = !game.own.has(snake.id);
    row.querySelector(".stats").textContent = `Длина ${snake.length} · HP ${snake.health}`;
    return row;
  });
  game.roster.replaceChildren(...rows);
  const overlay = renderAnalysis(game, frame, game.frames[index + 1]);
  game.canvas.title = overlay?.paths ? "Линии показывают пути змеек в выбранном розыгрыше." :
    overlay?.targets ? "Стрелка — ход бота. Уголки — самые вероятные ходы других змеек." : "";
  drawBoard(game.canvas, board, snakes, game.colors, overlay);
}

function drawBoard(canvas, board, snakes, colors, { targets = [], paths = [] } = {}) {
  const { width, height } = board;
  if (width <= 0 || height <= 0 || width > 128 || height > 128) return;

  const cell = Math.min(48, Math.floor(768 / Math.max(width, height)));
  if (canvas.width !== width * cell || canvas.height !== height * cell) {
    canvas.width = width * cell;
    canvas.height = height * cell;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.fillStyle = boardColor;
  ctx.fillRect(0, 0, canvas.width, canvas.height);

  const column = ({ x }) => (x + .5) * cell;
  const row = ({ y }) => (height - y - .5) * cell;
  const dot = (spot, radius) => {
    ctx.beginPath();
    ctx.arc(column(spot), row(spot), cell * radius, 0, 2 * Math.PI);
    ctx.fill();
  };

  ctx.fillStyle = hazardColor;
  for (const spot of board.hazards ?? []) {
    ctx.fillRect(spot.x * cell, (height - spot.y - 1) * cell, cell, cell);
  }
  ctx.beginPath();
  ctx.strokeStyle = gridColor;
  ctx.lineWidth = 1;
  for (let x = 1; x < width; x++) {
    ctx.moveTo(x * cell + .5, 0);
    ctx.lineTo(x * cell + .5, canvas.height);
  }
  for (let y = 1; y < height; y++) {
    ctx.moveTo(0, y * cell + .5);
    ctx.lineTo(canvas.width, y * cell + .5);
  }
  ctx.stroke();

  ctx.lineCap = "round";
  ctx.lineWidth = cell * .59;
  for (const snake of snakes) {
    ctx.fillStyle = ctx.strokeStyle = colors.get(snake.id);
    for (let i = 0; i < snake.body.length; i++) {
      const spot = snake.body[i];
      const next = snake.body[i + 1];
      dot(spot, .295);
      if (next && Math.abs(spot.x - next.x) + Math.abs(spot.y - next.y) === 1) {
        ctx.beginPath();
        ctx.moveTo(column(spot), row(spot));
        ctx.lineTo(column(next), row(next));
        ctx.stroke();
      }
    }
  }

  // Тонкая тёмная обводка отделяет путь от тела того же цвета.
  ctx.lineJoin = "round";
  for (const { id, head, points } of paths) {
    ctx.beginPath();
    ctx.moveTo(column(head), row(head));
    for (const point of points) ctx.lineTo(column(point), row(point));
    ctx.lineWidth = cell * .125;
    ctx.strokeStyle = boardColor;
    ctx.stroke();
    ctx.lineWidth = cell * .065;
    ctx.strokeStyle = colors.get(id);
    ctx.stroke();
  }

  for (const snake of snakes) {
    ctx.fillStyle = colors.get(snake.id);
    dot(snake.head, .36);
    ctx.fillStyle = boardColor;
    for (const eye of [-.12, .12]) {
      ctx.beginPath();
      ctx.arc(column(snake.head) + eye * cell, row(snake.head) - .08 * cell, .06 * cell, 0, 2 * Math.PI);
      ctx.fill();
    }
  }

  for (const target of targets) {
    ctx.save();
    ctx.translate(column(target), row(target));
    ctx.scale(cell, cell);
    const food = board.food?.some(({ x, y }) => x === target.x && y === target.y);
    drawTarget(ctx, target.moves, colors, food);
    ctx.restore();
  }
  ctx.fillStyle = foodColor;
  for (const spot of board.food ?? []) dot(spot, .17);
}

// Начало координат в центре клетки назначения. Поворачиваем рисунок так,
// чтобы для каждого хода голова была слева, на расстоянии одной клетки.
function drawTarget(ctx, moves, colors, food) {
  const shared = moves.length > 1;
  ctx.lineJoin = "round";
  for (const move of moves) {
    ctx.save();
    ctx.rotate(Math.atan2(-move.dy, move.dx));
    ctx.strokeStyle = ctx.fillStyle = colors.get(move.id);
    if (shared) {
      ctx.beginPath();
      ctx.moveTo(-.5, -.5);
      ctx.lineTo(0, 0);
      ctx.lineTo(-.5, .5);
      ctx.clip();
    }
    ctx.beginPath();
    ctx.roundRect(-.44, -.44, .88, .88, .14);
    ctx.globalAlpha = move.own ? .2 : .04 + .54 * move.probability;
    ctx.fill();
    ctx.globalAlpha = move.own ? .9 : .12 + .7 * move.probability;
    ctx.lineWidth = .045;
    ctx.stroke();
    ctx.restore();
  }

  for (const move of moves) {
    if (!move.primary && !move.actual) continue;
    ctx.save();
    ctx.rotate(Math.atan2(-move.dy, move.dx));
    if (move.actual) {
      // В общей клетке кольцо сдвинуто к той змейке, которая сюда пришла.
      const offset = shared ? (food ? -.32 : -.24) : 0;
      const radius = shared ? (food ? .17 : .22) : .35;
      ctx.beginPath();
      ctx.arc(offset, 0, radius, 0, 2 * Math.PI);
      ctx.lineWidth = .115;
      ctx.strokeStyle = boardColor;
      ctx.stroke();
      ctx.lineWidth = .065;
      ctx.strokeStyle = actualColor;
      ctx.stroke();
    }
    if (move.primary) drawArrow(ctx, move.own, colors.get(move.id), shared, food);
    ctx.restore();
  }
}

function drawArrow(ctx, own, color, shared, food) {
  const tip = food ? -.23 : shared ? -.1 : .15;
  const size = food && shared ? .1 : food || shared ? .15 : .22;
  ctx.beginPath();
  if (own) {
    ctx.moveTo(-.63, 0);
    ctx.lineTo(tip, 0);
  }
  ctx.moveTo(tip - size, -size);
  ctx.lineTo(tip, 0);
  ctx.lineTo(tip - size, size);
  ctx.strokeStyle = boardColor;
  ctx.lineWidth = .18;
  ctx.stroke();
  ctx.strokeStyle = color;
  ctx.lineWidth = .105;
  ctx.stroke();
}
