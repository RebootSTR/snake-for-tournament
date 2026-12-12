//! Запись логов не должна задерживать ответ бота.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Instant;

use serde::Serialize;

#[derive(Serialize)]
pub(super) struct Sample {
    pub game: String,
    pub snake: String,
    pub turn: u32,
    pub opponents: usize,
    pub revision: u64,
    pub timeout_ms: u64,
    pub budget_ms: u64,
    pub queue_us: u64,
    pub lock_us: u64,
    pub predict_us: u64,
    pub decide_us: u64,
    pub compute_us: u64,
    pub cpu_us: Option<u64>,
    pub elapsed_us: u64,
    pub handler_resumed: bool,
}

pub(super) struct Log {
    sender: SyncSender<Sample>,
    dropped: Arc<AtomicU64>,
}

impl Log {
    pub fn start() -> Option<Arc<Self>> {
        if !tracing::enabled!(target: "move_timing", tracing::Level::INFO) {
            return None;
        }
        let (sender, receiver) = sync_channel::<Sample>(256);
        let dropped = Arc::new(AtomicU64::new(0));
        let counter = dropped.clone();
        let writer = std::thread::Builder::new()
            .name("move-timing".into())
            .spawn(move || {
                for sample in receiver {
                    let lost = counter.swap(0, Ordering::Relaxed);
                    if lost > 0 {
                        tracing::warn!(target: "move_timing", lost, "переполнена очередь замеров");
                    }
                    if let Ok(line) = serde_json::to_string(&sample) {
                        tracing::info!(target: "move_timing", "move_timing {line}");
                    }
                }
            });
        if let Err(error) = writer {
            tracing::warn!(%error, "не удалось запустить запись времени хода");
            return None;
        }
        Some(Arc::new(Self { sender, dropped }))
    }
}

// Если клиент ушёл до завершения spawn_blocking, результат всё равно будет
// уничтожен на рабочем потоке. Сохраняем и такие замеры для разбора таймаутов.
pub(super) struct Pending {
    pub log: Arc<Log>,
    pub received: Instant,
    pub sample: Option<Sample>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(mut sample) = self.sample.take() {
            sample.elapsed_us = self.received.elapsed().as_micros() as u64;
            if self.log.sender.try_send(sample).is_err() {
                self.log.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn cpu_us() -> Option<u64> {
    use rustix::time::{ClockId, clock_gettime};
    let cpu = clock_gettime(ClockId::ThreadCPUTime);
    std::time::Duration::try_from(cpu)
        .ok()
        .map(|d| d.as_micros() as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn cpu_us() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::AppearanceStore;
    use crate::server::{AppState, make_move};
    use crate::settings::Settings;
    use axum::{body::Bytes, extract::State};
    use serde_json::json;

    #[tokio::test]
    async fn move_is_measured_even_when_the_log_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let appearance = AppearanceStore::load_file(dir.path().join("appearance.toml")).await;
        let settings = Settings::default();
        let budget = 500 * settings.time.budget_percent / 100;
        let mut state = AppState::with_appearance(settings, appearance).unwrap();
        let (sender, receiver) = sync_channel(1);
        let dropped = Arc::new(AtomicU64::new(0));
        state.timing = Some(Arc::new(Log {
            sender,
            dropped: dropped.clone(),
        }));
        let snake = |id: &str, x: i32| {
            let cell = json!({"x": x, "y": 2});
            json!({"id": id, "health": 100, "head": cell, "body": [cell, cell, cell], "length": 3})
        };
        let body = Bytes::from(
            json!({
                "game": {"id": "test", "timeout": 500}, "turn": 0,
                "you": snake("our", 2),
                "board": {"width": 11, "height": 11, "snakes": [snake("our", 2), snake("other", 8)]}
            })
            .to_string(),
        );
        // Записи пока никто не читает. Второй ход обязан закончиться и без читателя.
        for _ in 0..2 {
            let _ = make_move(State(state.clone()), body.clone()).await;
        }
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        let sample = receiver.try_recv().unwrap();
        assert_eq!(sample.game, "test");
        assert_eq!(sample.snake, "our");
        assert_eq!(sample.turn, 0);
        assert_eq!(sample.opponents, 1);
        assert_eq!(sample.budget_ms, budget);
        assert!(sample.handler_resumed);
        assert!(sample.elapsed_us >= sample.queue_us + sample.lock_us + sample.compute_us);
        assert!(sample.compute_us >= sample.predict_us + sample.decide_us);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(sample.cpu_us.is_some());
    }
}
