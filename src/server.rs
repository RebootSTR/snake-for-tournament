//! HTTP-сервер: эндпоинты Battlesnake API.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::api::{GameState, InfoResponse, MoveResponse};
use crate::appearance::{Appearance, AppearanceStore};
use crate::context::Context;
use crate::geometry::Direction;
use crate::monitor::{self, Monitor, Phase};
use crate::predict::{self, Model, Predictor};
use crate::rollout;
use crate::settings::Settings;
use crate::strategy::{self, Strategy};
use crate::team::Team;

mod live_settings;
mod timing;

struct Configuration {
    revision: u64,
    settings: Settings,
    strategies: Vec<Box<dyn Strategy>>,
    team: Team,
}

impl Configuration {
    fn new(settings: Settings) -> Result<Self, String> {
        let strategies = strategy::select(Some(&settings.strategies.enabled.join(",")))?;
        let team = Team::new(settings.team.names.iter().map(String::as_str));
        Ok(Self {
            revision: 0,
            settings,
            strategies,
            team,
        })
    }
}

struct Game {
    config: Arc<Configuration>,
    predictor: tokio::sync::Mutex<Predictor>,
}

impl Game {
    fn new(config: Arc<Configuration>) -> Self {
        Self {
            config,
            predictor: Default::default(),
        }
    }
}

struct TrackedGame {
    game: Arc<Game>,
    touched: Instant,
}

struct LiveState {
    current: Arc<Configuration>,
    // У каждой змейки в матче своя конфигурация и прогноз, даже если сервер обслуживает обе.
    games: HashMap<String, TrackedGame>,
}

#[derive(Clone)]
pub struct AppState {
    baseline: Arc<Configuration>,
    live: Arc<Mutex<LiveState>>,
    models: Arc<Vec<Model>>,
    monitor: Option<Arc<Monitor>>,
    timing: Option<Arc<timing::Log>>,
    appearance: Arc<AppearanceStore>,
}

impl AppState {
    /// Состояние сервера по настройкам. Настройки уже проверены (`Settings::validate`).
    pub async fn new(settings: Settings) -> Result<Self, String> {
        Self::with_appearance(settings, AppearanceStore::load().await)
    }

    fn with_appearance(settings: Settings, appearance: AppearanceStore) -> Result<Self, String> {
        let monitor = Monitor::new(&settings.monitor.password).map(Arc::new);
        let baseline = Arc::new(Configuration::new(settings)?);
        Ok(Self {
            live: Arc::new(Mutex::new(LiveState {
                current: baseline.clone(),
                games: HashMap::new(),
            })),
            baseline,
            models: Arc::new(predict::library()),
            monitor,
            timing: timing::Log::start(),
            appearance: Arc::new(appearance),
        })
    }

    fn current(&self) -> Arc<Configuration> {
        self.live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current
            .clone()
    }

    fn activate(&self, mut config: Configuration) -> Arc<Configuration> {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        if config.settings != live.current.settings {
            config.revision = live.current.revision + 1;
            live.current = Arc::new(config);
            tracing::info!(
                revision = live.current.revision,
                "настройки для новых игр обновлены"
            );
        }
        live.current.clone()
    }

    fn game(&self, key: String) -> Arc<Game> {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        live.games.retain(|_, tracked| {
            let minutes = tracked.game.config.settings.time.game_memory_minutes;
            let ttl = Duration::from_secs(minutes.saturating_mul(60));
            now.duration_since(tracked.touched) < ttl
        });
        let config = live.current.clone();
        let tracked = live.games.entry(key).or_insert_with(|| TrackedGame {
            game: Arc::new(Game::new(config)),
            touched: now,
        });
        tracked.touched = now;
        tracked.game.clone()
    }

    fn finish_game(&self, key: &str) -> Arc<Game> {
        let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        live.games
            .remove(key)
            .map(|tracked| tracked.game)
            .unwrap_or_else(|| Arc::new(Game::new(live.current.clone())))
    }
}

/// Ключ памяти: игра и наша змейка в ней.
fn memory_key(gs: &GameState) -> String {
    format!("{}/{}", gs.game.id, gs.you.id)
}

pub fn router(state: AppState) -> Router {
    let monitoring = state
        .monitor
        .clone()
        .map(|monitor| monitor::router(monitor, state.appearance.clone()));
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

pub fn router_with_settings_token(state: AppState, token: &str) -> Result<Router, String> {
    let admin = live_settings::router(state.clone(), token)?;
    Ok(router(state).merge(admin))
}

/// Ответ на `GET /`: версия API и сохранённый внешний вид с запасными значениями из настроек.
async fn info(State(app): State<AppState>) -> impl IntoResponse {
    let config = app.current();
    let defaults = &config.settings.appearance;
    let look = app.appearance.saved().unwrap_or_else(|| Appearance {
        color: defaults.color.clone(),
        head: defaults.head.clone(),
        tail: defaults.tail.clone(),
    });
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(InfoResponse {
            apiversion: "1",
            author: defaults.author.clone(),
            color: look.color,
            head: look.head,
            tail: look.tail,
            version: env!("CARGO_PKG_VERSION"),
        }),
    )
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
        monitor.publish(&body, || Phase::Start);
    }
    let game = app.game(memory_key(&gs));
    // Имена всех змеек и кого мы считаем напарниками: так проверяем, что список команды совпадает
    // с тем, как Arena присылает имена.
    let others = gs.board.snakes.iter().filter(|s| s.id != gs.you.id);
    let names: Vec<&str> = others.clone().map(|s| s.name.as_str()).collect();
    let mates: Vec<&str> = others
        .filter(|s| game.config.team.contains(&s.name))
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
        settings_revision = game.config.revision,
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
    let game = app.game(memory_key(&gs));
    // Расчёт может быть тяжёлым (поиск вперёд), поэтому уводим его с потоков, обслуживающих сеть.
    let queued = Instant::now();
    let result = tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        // Прогноз ходов других змеек (см. docs/prediction.md).
        let config = &game.config;
        let mut predictor = game.predictor.blocking_lock();
        let compute = Instant::now();
        let cpu_start = app.timing.as_ref().and_then(|_| timing::cpu_us());
        predictor.observe(
            &gs,
            &app.models,
            Some(&gs.you.id),
            &config.team,
            &config.settings,
        );
        let forecasts = predictor.forecasts(&config.settings.predict);
        let predicted = Instant::now();
        let predict_us = (predicted - compute).as_micros() as u64;

        let ctx = Context::build(
            &gs,
            received,
            &config.team,
            Some(&forecasts),
            &config.settings,
        );
        // Розыгрыш стратегий вперёд, если включён (`rollout.enabled`), иначе выбор по приоритету.
        let inputs = rollout::Inputs {
            strategies: &config.strategies,
            models: &app.models,
            predictor: &predictor,
            team: &config.team,
        };
        let (decision, rollouts) = rollout::decide_live(&ctx, &inputs);
        let decided = Instant::now();
        let cpu_us = cpu_start.and_then(|start| timing::cpu_us()?.checked_sub(start));
        let budget_ms = (ctx.deadline - received).as_millis() as u64;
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
        record(&config.settings.record.games_dir, &gs, &body);
        drop(predictor);
        let direction = decision.dir;
        let compute_us = (decided - compute).as_micros() as u64;
        if let Some(monitor) = &app.monitor {
            // Решение принято. Отдаём готовые прогнозы без копирования и без повторного
            // запуска моделей, тактики или розыгрыша. Снимок нужен только зрителю.
            monitor.publish(&body, || {
                Phase::Move(monitor::Analysis {
                    decision,
                    moves: ctx.moves.each_ref().map(Into::into),
                    forecasts,
                    rollouts,
                    predict_us,
                    compute_us,
                    elapsed_us: (decided - received).as_micros() as u64,
                    budget_ms,
                    revision: config.revision,
                })
            });
        }
        let timing = app.timing.map(|log| timing::Pending {
            log,
            received,
            sample: Some(timing::Sample {
                game: gs.game.id,
                snake: gs.you.id,
                turn: gs.turn,
                opponents: gs.board.snakes.len().saturating_sub(1),
                revision: config.revision,
                timeout_ms: gs.game.timeout,
                budget_ms,
                queue_us: (started - queued).as_micros() as u64,
                lock_us: (compute - started).as_micros() as u64,
                predict_us,
                decide_us: (decided - predicted).as_micros() as u64,
                compute_us,
                cpu_us,
                elapsed_us: 0,
                handler_resumed: false,
            }),
        });
        (direction, timing)
    })
    .await;

    // `shout` не отправляем: его видят соперники, а имя стратегии выдало бы наш замысел.
    match result {
        Ok((direction, mut pending)) => {
            if let Some(sample) = pending.as_mut().and_then(|p| p.sample.as_mut()) {
                sample.handler_resumed = true;
            }
            Json(MoveResponse {
                direction,
                shout: None,
            })
        }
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
        monitor.publish(&body, || Phase::End);
    }
    let game = app.finish_game(&memory_key(&gs));
    let config = &game.config;
    let mut predictor = game.predictor.lock().await;
    record(&config.settings.record.games_dir, &gs, &body);
    // Итог прогноза: насколько хорошо мы угадывали ходы каждой змейки.
    predictor.observe(
        &gs,
        &app.models,
        Some(&gs.you.id),
        &config.team,
        &config.settings,
    );
    for (_, track) in predictor.tracks() {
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
        settings_revision = config.revision,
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::Request;
    use futures_util::StreamExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    #[tokio::test]
    async fn only_the_monitor_receives_the_decision_and_forecasts() {
        let directory = tempfile::tempdir().unwrap();
        let store = AppearanceStore::load_file(directory.path().join("appearance.toml")).await;
        let mut settings = Settings::default();
        settings.monitor.password = "test-password".into();
        settings.rollout.depth = 3;
        let app = router(AppState::with_appearance(settings, store).unwrap());
        let login = Request::post("/monitor/live")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"password":"test-password"}"#))
            .unwrap();
        let stream = app.clone().oneshot(login).await.unwrap();
        assert_eq!(stream.status(), StatusCode::OK);
        let mut events = stream.into_body().into_data_stream();
        let _ready = events.next().await.unwrap().unwrap();

        let snake = |id: &str, x: i32| {
            let head = json!({"x": x, "y": 2});
            json!({"id": id, "health": 90, "head": head, "body": [head, head, head], "length": 3})
        };
        let state = json!({
            "game": {"id": "test", "timeout": 500}, "turn": 7,
            "you": snake("our", 0),
            "board": {"width": 11, "height": 11, "snakes": [snake("our", 0), snake("other", 8)]},
            "extra": "неизвестное поле вебхука"
        });
        let body = format!("{}\n", serde_json::to_string_pretty(&state).unwrap());
        let request = Request::post("/move").body(Body::from(body)).unwrap();
        let reply = app.oneshot(request).await.unwrap();
        let reply: Value =
            serde_json::from_slice(&to_bytes(reply.into_body(), 4096).await.unwrap()).unwrap();

        let chunk = tokio::time::timeout(Duration::from_secs(2), events.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let sse = std::str::from_utf8(&chunk).unwrap();
        assert!(sse.starts_with("event: move\n"));
        let data = sse
            .lines()
            .filter_map(|s| s.strip_prefix("data: "))
            .collect::<Vec<_>>()
            .join("\n");
        let mut event: Value = serde_json::from_str(&data).unwrap();
        let analysis = event.as_object_mut().unwrap().remove("analysis").unwrap();
        assert_eq!(event, state);
        assert_eq!(reply, json!({"move": analysis["decision"]["dir"]}));
        assert!(analysis["decision"]["strategy"].is_string());
        let lines = analysis["rollouts"].as_array().unwrap();
        assert!(lines.len() > 1);
        let chosen = lines
            .iter()
            .find(|line| {
                line["strategy"] == analysis["decision"]["strategy"]
                    && line["first"] == reply["move"]
            })
            .unwrap();
        let (dx, dy) = Direction::ALL
            .into_iter()
            .find(|dir| dir.as_str() == reply["move"])
            .unwrap()
            .delta();
        assert_eq!(chosen["paths"]["our"][0], json!([dx, 2 + dy]));
        for id in ["our", "other"] {
            assert_eq!(chosen["paths"][id].as_array().unwrap().len(), 3);
        }
        for (i, dir) in Direction::ALL.iter().enumerate() {
            assert_eq!(analysis["moves"][i]["dir"], dir.as_str());
        }
        assert_eq!(analysis["moves"][2]["danger"], "Death");
        assert_eq!(analysis["moves"][2]["space"], 0);
        assert_eq!(analysis["forecasts"].as_object().unwrap().len(), 1);
        let probs = analysis["forecasts"]["other"].as_array().unwrap();
        assert_eq!(probs.len(), 4);
        assert!((probs.iter().map(|p| p.as_f64().unwrap()).sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(
            analysis["compute_us"].as_u64().unwrap() >= analysis["predict_us"].as_u64().unwrap()
        );
    }

    fn update_appearance(password: &str, look: &Value) -> Request<Body> {
        Request::put("/monitor/appearance")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "password": password, "appearance": look }).to_string(),
            ))
            .unwrap()
    }

    async fn metadata(app: &Router) -> Value {
        let response = app
            .clone()
            .oneshot(Request::get("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn only_monitor_login_can_save_the_appearance_and_it_survives_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("appearance.toml");
        let mut settings = Settings::default();
        settings.monitor.password = "test-password".into();
        settings.appearance.author = "Author".into();
        let store = AppearanceStore::load_file(path.clone()).await;
        let app = router(AppState::with_appearance(settings.clone(), store).unwrap());
        let initial = metadata(&app).await;
        assert_eq!(initial["color"], settings.appearance.color);
        let look = json!({ "color": "#54c0b3", "head": "bee", "tail": "bolt" });

        let response = app
            .clone()
            .oneshot(update_appearance("unauthorized", &look))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let invalid = json!({ "color": "#xyz", "head": "beluga", "tail": "curled" });
        let response = app
            .clone()
            .oneshot(update_appearance("test-password", &invalid))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!path.exists());
        assert_eq!(metadata(&app).await, initial);

        let response = app
            .clone()
            .oneshot(update_appearance("test-password", &look))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let saved = metadata(&app).await;
        for key in ["color", "head", "tail"] {
            assert_eq!(saved[key], look[key]);
        }
        assert_eq!(saved["author"], "Author");
        assert_eq!(saved["apiversion"], "1");
        drop(app);

        settings.monitor.password.clear();
        let store = AppearanceStore::load_file(path).await;
        let restarted = router(AppState::with_appearance(settings, store).unwrap());
        assert_eq!(metadata(&restarted).await, saved);
        let response = restarted
            .oneshot(update_appearance("test-password", &look))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_failed_write_leaves_the_served_appearance_intact() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("appearance.toml");
        std::fs::create_dir(&path).unwrap();
        let store = AppearanceStore::load_file(path).await;
        let mut settings = Settings::default();
        settings.monitor.password = "test-password".into();
        let app = router(AppState::with_appearance(settings, store).unwrap());
        let initial = metadata(&app).await;
        let look = json!({ "color": "#553366", "head": "beluga", "tail": "curled" });
        let response = app
            .clone()
            .oneshot(update_appearance("test-password", &look))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let response: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert!(response["error"].as_str().unwrap().contains("файл"));
        assert_eq!(metadata(&app).await, initial);
    }
}
