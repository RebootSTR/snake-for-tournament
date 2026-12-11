//! Стратегии игры.
//!
//! Каждая стратегия лежит в своей папке и состоит из:
//! - `README.md` — описание для людей: зачем, когда, что делает, **инварианты, которые нельзя ломать**;
//! - `check.rs` — **проверка**: нужна ли стратегия в текущей обстановке и насколько срочно;
//! - `play.rs` — **управляющий код**: какой ход сделать.
//!
//! Бот (`crate::brain`) спрашивает у всех стратегий `check`, сортирует их по приоритету
//! и берёт ход у первой, которая смогла его предложить.
//!
//! Обзор, общий контракт и порядок безопасной правки — в `src/strategy/README.md`.
//! Как добавить стратегию: создать папку `src/strategy/<имя>/` с `README.md`, `mod.rs`, `check.rs`,
//! `play.rs` (по образцу соседних), объявить модуль ниже и добавить её в `registry()`.

use crate::context::Context;
use crate::geometry::Direction;

pub mod eat;
pub mod escape;
pub mod hunt;
pub mod squeeze;
pub mod survive;

pub trait Strategy: Send + Sync {
    /// Короткое имя: в логах и в переменной `SNAKE_STRATEGIES`.
    fn name(&self) -> &'static str;

    /// Проверка: `None` — стратегия сейчас не нужна, `Some(p)` — нужна с приоритетом `p`
    /// (больше — важнее, шкала в `priority`).
    fn check(&self, ctx: &Context) -> Option<u32>;

    /// Управляющий код: ход или `None`, если подходящего хода стратегия не нашла.
    /// Тогда бот перейдёт к следующей стратегии по приоритету.
    fn play(&self, ctx: &Context) -> Option<Direction>;
}

/// Общая шкала приоритетов, чтобы стратегии было легко сравнивать. Из неё взяты значения
/// по умолчанию; сами приоритеты стратегий задаются в `settings.toml`.
pub mod priority {
    /// Без этого погибнем в ближайшие ходы.
    pub const URGENT: u32 = 90;
    pub const HIGH: u32 = 60;
    pub const NORMAL: u32 = 50;
    pub const LOW: u32 = 40;
    /// Запасной вариант, который применим всегда.
    pub const FALLBACK: u32 = 10;
}

/// Все стратегии. При равном приоритете раньше спрашивается та, что выше в списке.
pub fn registry() -> Vec<Box<dyn Strategy>> {
    vec![
        Box::new(eat::Eat),
        Box::new(hunt::Hunt),
        Box::new(escape::Escape),
        Box::new(squeeze::Squeeze),
        Box::new(survive::Survive),
    ]
}

/// Выбор стратегий по списку имён через запятую (`SNAKE_STRATEGIES=eat,survive`).
/// Пустой список или `None` — все стратегии.
pub fn select(names: Option<&str>) -> Result<Vec<Box<dyn Strategy>>, String> {
    let wanted: Vec<&str> = names
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let all = registry();
    if wanted.is_empty() {
        return Ok(all);
    }
    let known: Vec<&str> = all.iter().map(|s| s.name()).collect();
    if let Some(bad) = wanted.iter().find(|w| !known.contains(w)) {
        return Err(format!(
            "неизвестная стратегия {bad:?}, есть: {}",
            known.join(", ")
        ));
    }
    Ok(all
        .into_iter()
        .filter(|s| wanted.contains(&s.name()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_filters_and_rejects_unknown() {
        assert_eq!(select(None).unwrap().len(), registry().len());
        assert_eq!(select(Some(" ")).unwrap().len(), registry().len());
        let picked = select(Some("survive, eat")).unwrap();
        let names: Vec<_> = picked.iter().map(|s| s.name()).collect();
        assert_eq!(names, ["eat", "survive"]);
        assert!(select(Some("eat,fly")).is_err());
    }
}
