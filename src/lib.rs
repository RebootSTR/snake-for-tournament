//! Бот для Battlesnake.
//!
//! - `api` — типы запросов и ответов;
//! - `geometry`, `grid` — поле, направления, расстояния и заливка;
//! - `context` — оценка обстановки за ход (безопасность ходов, простор, расстояния);
//! - `strategy` — стратегии, каждая со своей проверкой (`check.rs`) и ходом (`play.rs`);
//! - `brain` — выбор стратегии и хода;
//! - `predict` — прогноз ходов других змеек по их прошлым ходам;
//! - `rollout` — розыгрыш стратегий на несколько ходов вперёд и выбор лучшей;
//! - `sim` — симулятор правил Standard для розыгрышей вперёд;
//! - `tactics` — ответы соседней змейки, территория и проверка выхода на втором ходу;
//! - `team` — имена змеек нашей команды (напарников не трогаем, пока на поле есть враги);
//! - `server` — HTTP-эндпоинты;
//! - `settings` — настройки запуска (`settings.toml`);
//! - `appearance` — внешний вид, сохранённый из панели мониторинга.

pub mod api;
mod appearance;
pub mod brain;
pub mod context;
pub mod geometry;
pub mod grid;
mod monitor;
pub mod predict;
pub mod rollout;
pub mod server;
pub mod settings;
pub mod sim;
pub mod strategy;
mod tactics;
pub mod team;

#[cfg(test)]
mod testkit;
