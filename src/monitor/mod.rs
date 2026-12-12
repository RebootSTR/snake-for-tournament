//! Один асинхронный поток наблюдения. Вебхуки не ждут клиента и не сериализуют события.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::sync::mpsc;

use crate::appearance::{Appearance, AppearanceStore};
use crate::brain::Decision;
use crate::context::{Danger, MoveInfo};
use crate::geometry::Direction;
use crate::predict::Forecasts;
use crate::rollout::Outcome;

// Верхняя граница очереди доставки для одной открытой сессии.
const PENDING_EVENTS: usize = 16;

pub(crate) enum Phase {
    Start,
    Move(Analysis),
    End,
}

#[derive(Serialize)]
pub(crate) struct Analysis {
    pub decision: Decision,
    // Направления в moves и вероятности каждой змейки идут в порядке Direction::ALL.
    pub moves: [MoveAssessment; 4],
    pub forecasts: Forecasts,
    #[serde(serialize_with = "serialize_rollouts")]
    pub rollouts: Vec<Outcome>,
    pub predict_us: u64,
    pub compute_us: u64,
    pub elapsed_us: u64,
    pub budget_ms: u64,
    pub revision: u64,
}

// Только при отправке SSE. Передаём id один раз на траекторию. После выбывания
// змейка пропадает из trace, поэтому её путь может быть короче остальных.
fn serialize_rollouts<S: Serializer>(
    outcomes: &[Outcome],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Line<'a> {
        strategy: &'static str,
        first: Direction,
        score: f64,
        died_at: Option<u32>,
        paths: BTreeMap<&'a str, Vec<[i32; 2]>>,
    }

    serializer.collect_seq(outcomes.iter().map(|outcome| {
        let mut paths = BTreeMap::new();
        for (id, head) in outcome.trace.iter().flatten() {
            paths
                .entry(id.as_str())
                .or_insert_with(|| Vec::with_capacity(outcome.trace.len()))
                .push([head.x, head.y]);
        }
        Line {
            strategy: outcome.strategy,
            first: outcome.first,
            score: outcome.score,
            died_at: outcome.died_at,
            paths,
        }
    }))
}

#[derive(Serialize)]
pub(crate) struct MoveAssessment {
    dir: Direction,
    danger: Danger,
    space: usize,
    eats: bool,
}

impl From<&MoveInfo> for MoveAssessment {
    fn from(info: &MoveInfo) -> Self {
        Self {
            dir: info.dir,
            danger: info.danger(),
            space: info.space,
            eats: info.eats,
        }
    }
}

struct Frame {
    phase: Phase,
    body: Bytes,
}

struct Feed {
    sender: mpsc::Sender<Frame>,
    overflowed: Arc<AtomicBool>,
}

pub(crate) struct Monitor {
    password: String,
    feed: RwLock<Option<Feed>>,
}

impl Monitor {
    pub(crate) fn new(password: &str) -> Option<Self> {
        (!password.is_empty()).then(|| Self {
            password: password.to_owned(),
            feed: RwLock::default(),
        })
    }

    fn authorized(&self, password: &str) -> bool {
        bool::from(self.password.as_bytes().ct_eq(password.as_bytes()))
    }

    pub(crate) fn publish(&self, body: &Bytes, phase: impl FnOnce() -> Phase) {
        // Чтение совместимо с другими вебхуками. Если сессия открывается или закрывается,
        // ход продолжится сразу. Без подписчика тело запроса даже не клонируется.
        let Ok(slot) = self.feed.try_read() else {
            return;
        };
        let Some(feed) = slot.as_ref() else { return };
        if feed.overflowed.load(Ordering::Relaxed) {
            return;
        }
        match feed.sender.try_reserve() {
            Ok(slot) => slot.send(Frame {
                phase: phase(),
                body: body.clone(),
            }),
            Err(mpsc::error::TrySendError::Full(_)) => {
                feed.overflowed.store(true, Ordering::Relaxed);
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {}
        }
    }

    fn subscribe(self: &Arc<Self>) -> Option<Subscription> {
        let mut slot = self.feed.write().unwrap_or_else(|err| err.into_inner());
        if slot.is_some() {
            return None;
        }
        let (sender, receiver) = mpsc::channel(PENDING_EVENTS);
        let overflowed = Arc::new(AtomicBool::new(false));
        *slot = Some(Feed {
            sender,
            overflowed: Arc::clone(&overflowed),
        });
        Some(Subscription {
            monitor: Arc::clone(self),
            receiver,
            overflowed,
        })
    }
}

struct Subscription {
    monitor: Arc<Monitor>,
    receiver: mpsc::Receiver<Frame>,
    overflowed: Arc<AtomicBool>,
}

impl Subscription {
    async fn next_event(&mut self) -> Option<Event> {
        loop {
            if self.overflowed.load(Ordering::Relaxed) {
                return None;
            }
            let frame = self.receiver.recv().await?;
            if self.overflowed.load(Ordering::Relaxed) {
                return None;
            }
            let Ok(raw) = std::str::from_utf8(&frame.body) else {
                continue;
            };
            let event = Event::default();
            return Some(match frame.phase {
                Phase::Start => event.event("start").data(raw),
                Phase::End => event.event("end").data(raw),
                Phase::Move(analysis) => {
                    // Сохраняем поля вебхука для открытых вкладок. Тело уже проверено
                    // как GameState, добавляем поле без повторного разбора всей доски.
                    let event = event.event("move");
                    let (Some(prefix), Ok(json)) = (
                        raw.trim_end().strip_suffix('}'),
                        serde_json::to_string(&analysis),
                    ) else {
                        return Some(event.data(raw));
                    };
                    let mut data = event.into_data_writer();
                    write!(data, r#"{prefix},"analysis":{json}}}"#).ok()?;
                    data.into_event()
                }
            });
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut slot = self
            .monitor
            .feed
            .write()
            .unwrap_or_else(|err| err.into_inner());
        *slot = None;
    }
}

#[derive(Clone)]
struct Dashboard {
    monitor: Arc<Monitor>,
    appearance: Arc<AppearanceStore>,
}

pub(crate) fn router(monitor: Arc<Monitor>, appearance: Arc<AppearanceStore>) -> Router {
    Router::new()
        .route("/monitor", get(page))
        .route("/monitor/ui.css", get(styles))
        .route("/monitor/ui.js", get(script))
        .route("/monitor/game.mjs", get(game_script))
        .route("/monitor/live", post(live))
        .route("/monitor/appearance", put(update_appearance))
        .with_state(Dashboard {
            monitor,
            appearance,
        })
}

async fn page() -> impl IntoResponse {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_FRAME_OPTIONS, "DENY"),
        ],
        Html(include_str!("index.html")),
    )
}

async fn styles() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("ui.css"),
    )
}

async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("ui.js"),
    )
}

async fn game_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("game.mjs"),
    )
}

#[derive(Deserialize)]
struct Login {
    password: String,
}

async fn live(State(dashboard): State<Dashboard>, Json(login): Json<Login>) -> Response {
    if !dashboard.monitor.authorized(&login.password) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(subscription) = dashboard.monitor.subscribe() else {
        return StatusCode::CONFLICT.into_response();
    };
    let ready = stream::once(async { Ok::<_, Infallible>(Event::default().comment("connected")) });
    let events = stream::unfold(subscription, |mut subscription| async move {
        let event = subscription.next_event().await?;
        Some((Ok(event), subscription))
    });
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Sse::new(ready.chain(events)).keep_alive(KeepAlive::new()),
    )
        .into_response()
}

#[derive(Deserialize)]
struct AppearanceUpdate {
    password: String,
    appearance: Appearance,
}

async fn update_appearance(
    State(dashboard): State<Dashboard>,
    Json(update): Json<AppearanceUpdate>,
) -> Response {
    if !dashboard.monitor.authorized(&update.password) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Err(message) = update.appearance.validate() {
        return appearance_error(StatusCode::UNPROCESSABLE_ENTITY, message).into_response();
    }
    match dashboard.appearance.save(update.appearance).await {
        Ok(appearance) => Json(appearance).into_response(),
        Err(message) => appearance_error(StatusCode::SERVICE_UNAVAILABLE, message).into_response(),
    }
}

fn appearance_error(status: StatusCode, message: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "error": message })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_subscription_receives_only_new_webhooks() {
        let monitor = Arc::new(Monitor::new("test-password").unwrap());
        let past = Bytes::from_static(b"{\"turn\":1}");
        let current = Bytes::from_static(b"{\"turn\":2}");
        monitor.publish(&past, || panic!("без зрителя кадр не собираем"));
        let mut subscription = monitor.subscribe().unwrap();
        assert!(monitor.subscribe().is_none());
        monitor.publish(&current, || Phase::Start);
        let frame = subscription.receiver.try_recv().unwrap();
        assert!(matches!(frame.phase, Phase::Start));
        assert_eq!(frame.body, current);
        assert!(subscription.receiver.try_recv().is_err());

        monitor.publish(&current, || Phase::End);
        drop(subscription);
        let mut reconnected = monitor.subscribe().unwrap();
        assert!(reconnected.receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_slow_client_fills_only_the_delivery_queue() {
        let monitor = Arc::new(Monitor::new("test-password").unwrap());
        let mut slow = monitor.subscribe().unwrap();
        let body = Bytes::from_static(b"{}");
        for _ in 0..PENDING_EVENTS {
            monitor.publish(&body, || Phase::Start);
        }
        monitor.publish(&body, || panic!("очередь уже заполнена"));
        assert_eq!(slow.receiver.len(), PENDING_EVENTS);
        assert!(slow.next_event().await.is_none());
        assert!(monitor.subscribe().is_none());
        drop(slow);
        let mut reconnected = monitor.subscribe().unwrap();
        assert!(reconnected.receiver.try_recv().is_err());
    }
}
