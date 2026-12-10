//! Запуск сервера.
//!
//! Настройки запуска — в `settings.toml` (см. `snake_battle::settings`). Переменные окружения:
//! - `PORT` — порт (по умолчанию 8000);
//! - `RUST_LOG` — уровень логов (`info` по умолчанию, `debug` покажет каждый ход);
//! - `SNAKE_SETTINGS` — другой файл настроек вместо `settings.toml`;
//! - `SNAKE_SETTINGS_TOKEN` — секрет для API загрузки настроек на каждый следующий матч;
//! - `DATABASE_URL` — PostgreSQL для внешнего вида. Локально вместо базы используется
//!   `appearance.local.toml` или путь из `SNAKE_APPEARANCE_FILE`;
//! - `SNAKE_SET="раздел.имя=значение; …"` — переопределить отдельные настройки;
//! - `SNAKE_STRATEGIES`, `SNAKE_TEAM`, `SNAKE_FORECAST` — короткие переопределения
//!   `strategies.enabled`, `team.names` и `forecast` (их используют скрипты).

use std::io::IsTerminal;

use snake_battle::server::{AppState, router, router_with_settings_token};
use snake_battle::settings;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    // Цветные коды — только в терминале: в файле логов они мешают читать.
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_ansi(std::io::stdout().is_terminal())
        .init();

    let port: u16 = match std::env::var("PORT") {
        Ok(p) => p
            .parse()
            .unwrap_or_else(|_| fail(&format!("PORT={p:?} — не число"))),
        Err(_) => 8000,
    };
    let (settings, source) = settings::load_from_env().unwrap_or_else(|e| fail(&e));
    let mut summary = serde_json::to_value(&settings).unwrap_or_default();
    summary["monitor"] = serde_json::json!({ "enabled": !settings.monitor.password.is_empty() });
    let state = AppState::new(settings).await.unwrap_or_else(|e| fail(&e));
    let app = match std::env::var("SNAKE_SETTINGS_TOKEN") {
        Ok(token) => router_with_settings_token(state, &token).unwrap_or_else(|e| fail(&e)),
        Err(std::env::VarError::NotPresent) => router(state),
        Err(_) => fail("SNAKE_SETTINGS_TOKEN должен быть строкой"),
    };

    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .unwrap_or_else(|e| fail(&format!("не удалось занять порт {port}: {e}")));
    tracing::info!(port, settings = %source, "сервер запущен");
    tracing::info!("настройки: {summary}");
    axum::serve(listener, app)
        .await
        .unwrap_or_else(|e| fail(&format!("сервер упал: {e}")));
}

fn fail(msg: &str) -> ! {
    eprintln!("ошибка: {msg}");
    std::process::exit(2);
}
