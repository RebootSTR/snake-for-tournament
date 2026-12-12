//! Аудит всех ходов в дуэлях Arena. Вход — JSONL состояний от details_to_states.py.
//! DUEL_DEPTH=5 cargo run --release --bin duelaudit -- games/.../verify/*.jsonl
//! Без спавна новой еды. Соперник может ответить в любом из четырёх направлений.
//! После одновременного хода можно выбрать новое продолжение для каждого ответа.
use serde_json::json;
use snake_battle::api::{Board, Coord, GameState};
use snake_battle::geometry::Direction;
use snake_battle::{grid, sim};
use std::io::{BufRead, BufReader};

#[derive(Clone, Copy, PartialEq)]
enum Goal {
    Win,
    Live,
}

fn free(board: &Board, p: Coord) -> bool {
    p.x >= 0
        && p.x < board.width
        && p.y >= 0
        && p.y < board.height
        && !board
            .snakes
            .iter()
            .any(|s| s.body[..s.body.len() - 1].contains(&p))
}

// Если защищающийся может пройти по свободным клеткам, не пересекаясь
// с любой возможной траекторией атакующего, форсированного выигрыша нет.
fn route(b: &Board, i: usize, p: Coord, mask: u128, turn: u32, depth: u32) -> bool {
    if p.x < 0
        || p.y < 0
        || p.x >= b.width
        || p.y >= b.height
        || b.snakes[1 - i].head.manhattan(p) <= turn
    {
        return false;
    }
    let n = p.y as u64 * b.width as u64 + p.x as u64;
    if n >= 128 || mask & (1 << n) != 0 || b.snakes.iter().any(|s| s.body.contains(&p)) {
        return false;
    }
    turn == depth
        || p.neighbors()
            .into_iter()
            .any(|q| route(b, i, q, mask | (1 << n), turn + 1, depth))
}

fn can(b: &Board, i: usize, goal: Goal, depth: u32) -> bool {
    if goal == Goal::Win
        && b.snakes[1 - i].health > depth as i32
        && b.snakes[1 - i]
            .head
            .neighbors()
            .into_iter()
            .any(|p| route(b, 1 - i, p, 0, 1, depth))
    {
        return false;
    }
    Direction::ALL
        .into_iter()
        .any(|d| after(b, i, d, goal, depth))
}

fn after(b: &Board, i: usize, d: Direction, goal: Goal, depth: u32) -> bool {
    let s = &b.snakes[i];
    let p = s.head.step(d);
    if !free(b, p) {
        return false;
    }
    if goal == Goal::Live && s.health > depth as i32 && route(b, i, p, 0, 1, depth) {
        return true;
    }
    for reply in Direction::ALL {
        let mut moves = [reply; 2];
        moves[i] = d;
        let mut next = b.clone();
        let out = sim::step(&mut next, &moves);
        if out.iter().any(|e| e.id == s.id) {
            return false;
        }
        if next.snakes.len() == 1 {
            continue;
        }
        if depth == 1 {
            if goal == Goal::Win {
                return false;
            }
        } else if !can(&next, i, goal, depth - 1) {
            return false;
        }
    }
    true
}

fn main() {
    let depth = std::env::var("DUEL_DEPTH").map_or(5, |v| v.parse::<u32>().unwrap());
    assert!((1..=12).contains(&depth));
    for path in std::env::args().skip(1) {
        let file = std::fs::File::open(path).unwrap();
        for line in BufReader::new(file).lines() {
            let gs: GameState = serde_json::from_str(&line.unwrap()).unwrap();
            let b = &gs.board;
            if b.snakes.len() != 2 {
                continue;
            }
            let Some(i) = b.snakes.iter().position(|s| s.id == gs.you.id) else {
                continue;
            };
            let mut sides = vec![];
            for j in [i, 1 - i] {
                let s = &b.snakes[j];
                let mut options = serde_json::Map::new();
                let attack = can(b, j, Goal::Win, depth);
                for d in Direction::ALL {
                    let p = s.head.step(d);
                    if !free(b, p) {
                        continue;
                    }
                    let win = attack && after(b, j, d, Goal::Win, depth);
                    let live = win || after(b, j, d, Goal::Live, depth);
                    let mut area = usize::MAX;
                    let mut max_other = 0;
                    for reply in Direction::ALL {
                        let mut moves = [reply; 2];
                        moves[j] = d;
                        let mut next = b.clone();
                        if sim::step(&mut next, &moves).iter().any(|e| e.id == s.id) {
                            area = 0;
                            max_other = b.width as usize * b.height as usize;
                            break;
                        }
                        if next.snakes.len() == 1 {
                            continue;
                        }
                        let sizes = grid::territory(&next);
                        area = area.min(sizes[j]);
                        max_other = max_other.max(sizes[1 - j]);
                    }
                    options.insert(d.as_str().to_owned(),json!({"win":win,"live":live,"min":area.min((b.width*b.height) as usize),"opp":max_other}));
                }
                sides.push(options);
            }
            println!(
                "{}",
                json!({"game":gs.game.id,"t":gs.turn,"depth":depth,"moves":sides})
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn position() -> Board {
        serde_json::from_value(json!({
            "height":5,"width":5,"food":[{"x":4,"y":4}],
            "snakes":[
                {"id":"a","name":"me","health":5,"length":4,"head":{"x":3,"y":4},
                 "body":[{"x":3,"y":4},{"x":3,"y":3},{"x":3,"y":2},{"x":3,"y":1}]},
                {"id":"b","name":"rival","health":1,"length":3,"head":{"x":4,"y":3},
                 "body":[{"x":4,"y":3},{"x":4,"y":2},{"x":4,"y":1}]}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn win_requires_surviving_all_replies_including_a_contested_meal() {
        let mut b = position();
        assert!(after(&b, 0, Right, Goal::Win, 1));
        assert!(!after(&b, 0, Left, Goal::Win, 1));
        assert!(after(&b, 0, Left, Goal::Live, 1));
        b.snakes[0].body.pop();
        b.snakes[0].length -= 1;
        assert!(!after(&b, 0, Right, Goal::Win, 1));
        assert!(!after(&b, 0, Right, Goal::Live, 1));
    }

    #[test]
    fn player_order_does_not_change_the_result() {
        let mut b = position();
        b.snakes.swap(0, 1);
        assert!(after(&b, 1, Right, Goal::Win, 3));
        assert!(!can(&b, 0, Goal::Live, 3));
    }
}
