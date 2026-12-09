//! Помощники для тестов: быстро собрать состояние игры.

use crate::api::{Battlesnake, Board, Coord, Game, GameState, Ruleset};

/// Змейка с телом `body` (от головы к хвосту).
pub fn snake(id: &str, body: &[(i32, i32)], health: i32) -> Battlesnake {
    let body: Vec<Coord> = body.iter().map(|&(x, y)| Coord::new(x, y)).collect();
    Battlesnake {
        id: id.to_string(),
        name: id.to_string(),
        health,
        head: body[0],
        length: body.len(),
        body,
        squad: String::new(),
    }
}

/// Состояние игры: `you` идёт первой в `board.snakes`, за ней `others`.
pub fn state(
    width: i32,
    height: i32,
    you: Battlesnake,
    others: Vec<Battlesnake>,
    food: &[(i32, i32)],
) -> GameState {
    let mut snakes = vec![you.clone()];
    snakes.extend(others);
    GameState {
        game: Game {
            id: "test-game".to_string(),
            ruleset: Ruleset::default(),
            map: "standard".to_string(),
            timeout: 500,
            source: String::new(),
        },
        turn: 10,
        board: Board {
            width,
            height,
            food: food.iter().map(|&(x, y)| Coord::new(x, y)).collect(),
            hazards: vec![],
            snakes,
        },
        you,
    }
}
