//! Типы запросов и ответов Battlesnake API v1 (см. docs/api.md).
//!
//! Мы описываем только поля, которые используем: неизвестные поля serde пропускает,
//! а необязательные имеют значения по умолчанию. Поэтому парсер не упадёт,
//! если движок пришлёт что-то новое или не пришлёт что-то необязательное.

use serde::{Deserialize, Serialize};

/// Клетка поля. `(0,0)` — левый нижний угол, `y` растёт вверх.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct Coord {
    pub x: i32,
    pub y: i32,
}

impl Coord {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Тело запросов `/start`, `/move`, `/end`.
#[derive(Debug, Clone, Deserialize)]
pub struct GameState {
    pub game: Game,
    pub turn: u32,
    pub board: Board,
    pub you: Battlesnake,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Game {
    pub id: String,
    #[serde(default)]
    pub ruleset: Ruleset,
    #[serde(default)]
    pub map: String,
    /// Сколько миллисекунд у нас есть на ответ.
    #[serde(default = "default_timeout")]
    pub timeout: u64,
    /// `tournament`, `league`, `arena`, `challenge`, `custom` или пусто (локальный CLI).
    #[serde(default)]
    pub source: String,
}

fn default_timeout() -> u64 {
    500
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Ruleset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub settings: RulesetSettings,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulesetSettings {
    #[serde(default = "default_food_spawn_chance")]
    pub food_spawn_chance: i32,
    #[serde(default = "default_minimum_food")]
    pub minimum_food: i32,
    #[serde(default = "default_hazard_damage")]
    pub hazard_damage_per_turn: i32,
}

impl Default for RulesetSettings {
    fn default() -> Self {
        Self {
            food_spawn_chance: default_food_spawn_chance(),
            minimum_food: default_minimum_food(),
            hazard_damage_per_turn: default_hazard_damage(),
        }
    }
}

fn default_food_spawn_chance() -> i32 {
    15
}
fn default_minimum_food() -> i32 {
    1
}
fn default_hazard_damage() -> i32 {
    14
}

#[derive(Debug, Clone, Deserialize)]
pub struct Board {
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub food: Vec<Coord>,
    #[serde(default)]
    pub hazards: Vec<Coord>,
    #[serde(default)]
    pub snakes: Vec<Battlesnake>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Battlesnake {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub health: i32,
    /// Клетки тела от головы к хвосту. Возможны повторы: на старте и после еды.
    pub body: Vec<Coord>,
    pub head: Coord,
    pub length: usize,
    #[serde(default)]
    pub squad: String,
}

/// Ответ на `GET /`.
#[derive(Debug, Clone, Serialize)]
pub struct InfoResponse {
    pub apiversion: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    pub color: String,
    pub head: String,
    pub tail: String,
    pub version: &'static str,
}

/// Ответ на `POST /move`.
#[derive(Debug, Clone, Serialize)]
pub struct MoveResponse {
    #[serde(rename = "move")]
    pub direction: crate::geometry::Direction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shout: Option<String>,
}
