//! HTTP-сервер: эндпоинты Battlesnake API.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::api::{GameState, InfoResponse, MoveResponse};
use crate::brain;
use crate::context::Context;
use crate::geometry::Direction;
use crate::monitor::{self, Monitor, Phase};
use crate::predict::{self, Model, Predictor};
use crate::settings::Settings;
use crate::strategy::{self, Strategy};
use crate::team::Team;

/// Что бот помнит об одной игре между ходами.
#[derive(Default)]
struct GameMemory {
    predictor: Predictor,
    touched: Option<Instant>,
}

#[derive(Clone)]
pub struct AppState {
    settings: Arc<Settings>,
    strategies: Arc<Vec<Box<dyn Strategy>>>,
    team: Arc<Team>,
    models: Arc<Vec<Model>>,
    /// Память по ключу `memory_key`: игра и наша змейка. Игры идут параллельно, а ходы одной
    /// игры — по очереди. Один сервер может вести в игре нескольких змеек (так делает
    /// `scripts/team.sh`), и у каждой своя память.
    games: Arc<Mutex<HashMap<String, GameMemory>>>,
    monitor: Option<Arc<Monitor>>,
}

impl AppState {
    /// Состояние сервера по настройкам. Настройки уже проверены (`Settings::validate`).
    pub fn new(settings: Settings) -> Result<Self, String> {
        let strategies = strategy::select(Some(&settings.strategies.enabled.join(",")))?;
        let team = Team::new(settings.team.names.iter().map(String::as_str));
        let monitor = Monitor::new(&settings.monitor.password).map(Arc::new);
        Ok(Self {
            settings: Arc::new(settings),
            strategies: Arc::new(strategies),
            team: Arc::new(team),
            models: Arc::new(predict::library()),
            games: Arc::default(),
            monitor,
        })
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Забрать память игры (или начать новую). После хода её нужно вернуть через `put_game`.
    fn take_game(&self, id: &str) -> GameMemory {
        let mut games = self.games.lock().unwrap_or_else(|e| e.into_inner());
        games.remove(id).unwrap_or_default()
    }

    fn put_game(&self, id: String, mut memory: GameMemory) {
        let now = Instant::now();
        memory.touched = Some(now);
        // Память об игре, для которой не пришёл `/end`, стирается через `time.game_memory_minutes`.
        let ttl = Duration::from_secs(self.settings.time.game_memory_minutes * 60);
        let mut games = self.games.lock().unwrap_or_else(|e| e.into_inner());
        games.retain(|_, g| g.touched.is_some_and(|t| now.duration_since(t) < ttl));
        games.insert(id, memory);
    }

    pub fn team(&self) -> &Team {
        &self.team
    }

    pub fn strategy_names(&self) -> Vec<&'static str> {
        self.strategies.iter().map(|s| s.name()).collect()
    }
}

/// Ключ памяти: игра и наша змейка в ней.
fn memory_key(gs: &GameState) -> String {
    format!("{}/{}", gs.game.id, gs.you.id)
}

pub fn router(state: AppState) -> Router {
    let monitoring = state.monitor.clone().map(monitor::router);
    let bot = Router::new()
        .route("/", get(info))
        .route("/start", post(start))
        .route("/move", post(make_move))
        .route("/end", post(end))
        .with_state(state);
    match monitoring {
        Some(monitoring) => bot.merge(monitoring),
        None => bot,
    }
}

/// Ответ на `GET /`: версия API и внешний вид змейки из `[appearance]`.
async fn info(State(app): State<AppState>) -> Json<InfoResponse> {
    let look = &app.settings.appearance;
    Json(InfoResponse {
        apiversion: "1",
        author: look.author.clone(),
        color: look.color.clone(),
        head: look.head.clone(),
        tail: look.tail.clone(),
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn start(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, JsonRejection> {
    // Сохраняем исходные байты, оставляя проверку Content-Type и JSON экстрактору Axum.
    let mut request = Request::new(Body::from(body.clone()));
    *request.headers_mut() = headers;
    let Json(gs) = Json::<GameState>::from_request(request, &app).await?;
    if let Some(monitor) = &app.monitor {
        monitor.publish(Phase::Start, &body);
    }
    // Имена всех змеек и кого мы считаем напарниками: так проверяем, что список команды совпадает
    // с тем, как Arena присылает имена.
    let others = gs.board.snakes.iter().filter(|s| s.id != gs.you.id);
    let names: Vec<&str> = others.clone().map(|s| s.name.as_str()).collect();
    let mates: Vec<&str> = others
        .filter(|s| app.team.contains(&s.name))
        .map(|s| s.name.as_str())
        .collect();
    tracing::info!(
        game = %gs.game.id,
        source = %gs.game.source,
        ruleset = %gs.game.ruleset.name,
        map = %gs.game.map,
        board = %format!("{}x{}", gs.board.width, gs.board.height),
        snakes = gs.board.snakes.len(),
        me = %gs.you.name,
        others = ?names,
        teammates = ?mates,
        timeout = gs.game.timeout,
        "start"
    );
    Ok(StatusCode::OK)
}

async fn make_move(State(app): State<AppState>, body: Bytes) -> Json<MoveResponse> {
    let received = Instant::now();
    let gs: GameState = match serde_json::from_slice(&body) {
        Ok(gs) => gs,
        Err(err) => {
            tracing::error!(%err, "не разобрал запрос /move, отвечаю вверх");
            return Json(MoveResponse {
                direction: Direction::Up,
                shout: None,
            });
        }
    };
    if let Some(monitor) = &app.monitor {
        monitor.publish(Phase::Move, &body);
    }
    // Расчёт может быть тяжёлым (поиск вперёд), поэтому уводим его с потоков, обслуживающих сеть.
    let result = tokio::task::spawn_blocking(move || {
        // Прогноз ходов других змеек (см. docs/prediction.md).
        let key = memory_key(&gs);
        let mut memory = app.take_game(&key);
        memory
            .predictor
            .observe(&gs, &app.models, Some(&gs.you.id), &app.team, &app.settings);
        let forecasts = memory.predictor.forecasts(&app.settings.predict);
        let predict_us = received.elapsed().as_micros() as u64;

        let ctx = Context::build(&gs, received, &app.team, Some(&forecasts), &app.settings);
        let decision = brain::decide(&ctx, &app.strategies);
        tracing::debug!(
            game = %gs.game.id,
            turn = gs.turn,
            strategy = decision.strategy,
            priority = decision.priority,
            dir = decision.dir.as_str(),
            predict_us,
            elapsed_us = received.elapsed().as_micros() as u64,
            "move"
        );
        app.put_game(key, memory);
        record(&app.settings.record.games_dir, &gs, &body);
        decision
    })
    .await;

    // `shout` не отправляем: его видят соперники, а имя стратегии выдало бы наш замысел.
    match result {
        Ok(decision) => Json(MoveResponse {
            direction: decision.dir,
            shout: None,
        }),
        Err(err) => {
            tracing::error!(%err, "расчёт хода упал, отвечаю вверх");
            Json(MoveResponse {
                direction: Direction::Up,
                shout: None,
            })
        }
    }
}

async fn end(State(app): State<AppState>, body: Bytes) -> StatusCode {
    let gs: GameState = match serde_json::from_slice(&body) {
        Ok(gs) => gs,
        Err(err) => {
            tracing::error!(%err, "не разобрал запрос /end");
            return StatusCode::BAD_REQUEST;
        }
    };
    if let Some(monitor) = &app.monitor {
        monitor.publish(Phase::End, &body);
    }
    record(&app.settings.record.games_dir, &gs, &body);
    // Итог прогноза: насколько хорошо мы угадывали ходы каждой змейки.
    let mut memory = app.take_game(&memory_key(&gs));
    memory
        .predictor
        .observe(&gs, &app.models, Some(&gs.you.id), &app.team, &app.settings);
    for (_, track) in memory.predictor.tracks() {
        tracing::info!(
            game = %gs.game.id,
            me = %gs.you.name,
            snake = %track.name,
            "прогноз: {}",
            track.stats.summary(&app.models)
        );
    }

    let alive = gs.board.snakes.iter().any(|s| s.id == gs.you.id);
    let winner = match gs.board.snakes.as_slice() {
        [only] => only.name.as_str(),
        [] => "ничья",
        _ => "?",
    };
    tracing::info!(
        game = %gs.game.id,
        turns = gs.turn,
        alive,
        winner,
        "end"
    );
    StatusCode::OK
}

/// Дописать полученное состояние игры строкой в `<dir>/<игра>-<змейка>.jsonl`. Формат тот же,
/// что у записей CLI, поэтому файлы читает `bin/predict`. Пустая `dir` — не записывать.
fn record(dir: &str, gs: &GameState, body: &[u8]) {
    if dir.is_empty() {
        return;
    }
    let path = Path::new(dir).join(format!("{}-{}.jsonl", gs.game.id, gs.you.id));
    // В JSON перевод строки вне строковых значений — просто пробел, а внутри строк он экранирован.
    let line: Vec<u8> = body
        .iter()
        .map(|&b| if b == b'\n' || b == b'\r' { b' ' } else { b })
        .chain(std::iter::once(b'\n'))
        .collect();
    let written = std::fs::create_dir_all(dir).and_then(|_| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?
            .write_all(&line)
    });
    if let Err(err) = written {
        tracing::warn!(path = %path.display(), %err, "не удалось записать игру");
    }
}
