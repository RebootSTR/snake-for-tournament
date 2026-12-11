"use strict";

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
  match.own.add(state.you.id);
  const latest = match.frames.at(-1);
  const isLatest = !latest || state.turn >= latest.turn;
  if (phase === "end") {
    if (isLatest) {
      rememberFrame(match, phase, state);
      match.ended = true;
      stopGameTimer(match);
    }
  } else if (!match.ended || !isLatest) {
    rememberFrame(match, phase, state);
    if (isLatest) {
      stopGameTimer(match);
      setGameStatus(match, "В игре");
      match.timer = setTimeout(() => {
        match.timer = undefined;
        setGameStatus(match, "Проигрыш", "loss");
      }, gameTimeoutMs);
    }
  }
  if (match.ended) {
    const survivors = match.frames.at(-1).board.snakes;
    const won = survivors.length === 1 && match.own.has(survivors[0].id);
    setGameStatus(match, won ? "Победа" : "Проигрыш", won ? "win" : "loss");
  }
  scheduleRender(match);
}

function rememberFrame(game, phase, { turn, board }) {
  const { frames, timeline } = game;
  const latest = frames.at(-1);
  let index = frames.length;
  if (latest && turn <= latest.turn) {
    index = turn === latest.turn ? frames.length - 1 : frames.findIndex((frame) => frame.turn >= turn);
  }
  if (frames[index]?.turn === turn) {
    if (phase !== "start") frames[index] = { turn, board };
    return;
  }

  const following = timeline.value === timeline.max;
  const selected = timeline.valueAsNumber;
  frames.splice(index, 0, { turn, board });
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
    ended: false,
    timer: undefined,
    colors: new Map([[state.you.id, palette[0]]]),
    canvas: card.querySelector("canvas"),
    timeline: card.querySelector(".timeline"),
    roster: card.querySelector(".roster"),
    status: card.querySelector(".match-status"),
    turn: card.querySelector(".turn"),
  };
  game.timeline.addEventListener("input", () => scheduleRender(game));
  games.set(id, game);
  byId("games").append(card);
  updateCount();
  return game;
}

function updateCount() {
  byId("game-count").textContent = games.size;
  byId("empty").hidden = games.size > 0;
}

function renderGame(game) {
  const { board, turn } = game.frames[game.timeline.valueAsNumber];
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
  drawBoard(game.canvas, board, snakes, game.colors);
}

function drawBoard(canvas, board, snakes, colors) {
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

  ctx.fillStyle = foodColor;
  for (const spot of board.food ?? []) dot(spot, .17);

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
    dot(snake.head, .36);
    ctx.fillStyle = boardColor;
    for (const eye of [-.12, .12]) {
      ctx.beginPath();
      ctx.arc(column(snake.head) + eye * cell, row(snake.head) - .08 * cell, .06 * cell, 0, 2 * Math.PI);
      ctx.fill();
    }
  }
}
