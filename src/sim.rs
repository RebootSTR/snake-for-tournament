//! Симулятор правил Standard: следующее поле по ходам всех змеек (`SPEC.md`, раздел 3.4).
//!
//! Порядок тот же, что у движка (`docs/rules.md`):
//! 1. все змейки ходят одновременно: новая голова, хвост убирается, здоровье −1;
//! 2. змейки, чья голова на еде, восстанавливают здоровье и растут (хвост удваивается), еда исчезает;
//! 3. выбывают: здоровье ≤ 0, голова за полем, затем столкновения — со своим телом, с чужим телом,
//!    голова в голову (проигрывает змейка не длиннее соперника). Столкновения считаются
//!    одновременно, а змейки, выбывшие от голода или стены в этот ход, препятствием уже не служат.
//!
//! Новая еда не появляется: где она появится, заранее не известно. Опасных зон в Standard нет.
//! Проверка на настоящих играх — `cargo run --release --bin simcheck`.

use crate::api::{Battlesnake, Board, Coord, GameState};
use crate::geometry::Direction;

/// Здоровье после еды.
pub const MAX_HEALTH: i32 = 100;

/// Причина выбывания. Строки — как у Arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    OutOfHealth,
    Wall,
    SelfCollision,
    SnakeCollision,
    HeadCollision,
}

impl Cause {
    pub const fn as_str(self) -> &'static str {
        match self {
            Cause::OutOfHealth => "out-of-health",
            Cause::Wall => "wall-collision",
            Cause::SelfCollision => "self-collision",
            Cause::SnakeCollision => "snake-collision",
            Cause::HeadCollision => "head-collision",
        }
    }
}

/// Змейка выбыла в этот ход.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elimination {
    pub id: String,
    pub cause: Cause,
    /// Кто убил: в чьё тело врезалась или кому проиграла голова в голову.
    pub by: Option<String>,
    /// Длина змейки в момент выбывания: по ней делят места при одновременном выбывании.
    pub length: usize,
}

/// Ход змейки, которая не ответила: как у движка — прямо, а если шеи нет — вверх.
pub fn default_move(snake: &Battlesnake) -> Direction {
    snake
        .body
        .iter()
        .find(|&&c| c != snake.head)
        .and_then(|&neck| {
            Direction::ALL
                .into_iter()
                .find(|&d| neck.step(d) == snake.head)
        })
        .unwrap_or(Direction::Up)
}

/// Сделать один ход на поле. `moves[i]` — ход змейки `board.snakes[i]`.
/// Выбывшие змейки убираются с поля и возвращаются в порядке поля.
pub fn step(board: &mut Board, moves: &[Direction]) -> Vec<Elimination> {
    assert_eq!(moves.len(), board.snakes.len(), "ход для каждой змейки");

    for (s, &dir) in board.snakes.iter_mut().zip(moves) {
        let head = s.head.step(dir);
        s.body.pop();
        s.body.insert(0, head);
        s.head = head;
        s.health -= 1;
    }

    let mut eaten = vec![false; board.food.len()];
    for s in &mut board.snakes {
        if let Some(i) = board.food.iter().position(|&f| f == s.head) {
            eaten[i] = true;
            s.health = MAX_HEALTH;
            if let Some(&tail) = s.body.last() {
                s.body.push(tail);
            }
        }
        s.length = s.body.len();
    }
    let mut kept = eaten.iter().map(|e| !e);
    board.food.retain(|_| kept.next().unwrap_or(true));

    let (w, h) = (board.width, board.height);
    let inside = |c: Coord| c.x >= 0 && c.y >= 0 && c.x < w && c.y < h;
    let snakes = &board.snakes;
    let mut out: Vec<Option<(Cause, Option<usize>)>> = snakes
        .iter()
        .map(|s| {
            if s.health <= 0 {
                Some((Cause::OutOfHealth, None))
            } else if !inside(s.head) {
                Some((Cause::Wall, None))
            } else {
                None
            }
        })
        .collect();
    let standing: Vec<bool> = out.iter().map(Option::is_none).collect();
    let hits_body = |s: &Battlesnake, o: &Battlesnake| o.body[1..].contains(&s.head);
    for (i, s) in snakes.iter().enumerate() {
        if !standing[i] {
            continue;
        }
        let standing = &standing;
        let others = || (0..snakes.len()).filter(move |&j| j != i && standing[j]);
        out[i] = if hits_body(s, s) {
            Some((Cause::SelfCollision, None))
        } else if let Some(j) = others().find(|&j| hits_body(s, &snakes[j])) {
            Some((Cause::SnakeCollision, Some(j)))
        } else {
            others()
                .find(|&j| snakes[j].head == s.head && s.body.len() <= snakes[j].body.len())
                .map(|j| (Cause::HeadCollision, Some(j)))
        };
    }

    let eliminated: Vec<Elimination> = out
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            o.map(|(cause, by)| Elimination {
                id: snakes[i].id.clone(),
                cause,
                by: by.map(|j| snakes[j].id.clone()),
                length: snakes[i].body.len(),
            })
        })
        .collect();
    let mut gone = out.iter().map(Option::is_some);
    board.snakes.retain(|_| !gone.next().unwrap_or(false));
    eliminated
}

/// Сделать ход в состоянии игры: поле, номер хода и `you` (если мы живы).
pub fn advance(gs: &mut GameState, moves: &[Direction]) -> Vec<Elimination> {
    let eliminated = step(&mut gs.board, moves);
    gs.turn += 1;
    if let Some(me) = gs.board.snakes.iter().find(|s| s.id == gs.you.id) {
        gs.you = me.clone();
    }
    eliminated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};
    use Direction::*;

    fn board(snakes: Vec<Battlesnake>, food: &[(i32, i32)]) -> Board {
        let mut gs = state(7, 7, snakes[0].clone(), snakes[1..].to_vec(), food);
        gs.board.snakes = snakes;
        gs.board
    }

    fn body(b: &Board, id: &str) -> Vec<(i32, i32)> {
        let s = b.snakes.iter().find(|s| s.id == id).expect("змейка жива");
        s.body.iter().map(|c| (c.x, c.y)).collect()
    }

    #[test]
    fn moves_loses_health_and_follows_tail() {
        // a идёт в клетку, где был хвост b: хвост уходит в тот же ход, это безопасно.
        let mut b = board(
            vec![
                snake("a", &[(1, 1), (1, 0), (0, 0)], 50),
                snake("b", &[(3, 1), (3, 2), (2, 2), (2, 1)], 50),
            ],
            &[],
        );
        let out = step(&mut b, &[Right, Down]);
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(body(&b, "a"), [(2, 1), (1, 1), (1, 0)]);
        assert_eq!(body(&b, "b"), [(3, 0), (3, 1), (3, 2), (2, 2)]);
        assert_eq!(b.snakes[0].health, 49);
        assert_eq!(b.snakes[0].head, Coord::new(2, 1));
    }

    #[test]
    fn eating_restores_health_grows_and_removes_food() {
        let mut b = board(
            vec![snake("a", &[(1, 1), (1, 0), (0, 0)], 1)],
            &[(1, 2), (5, 5)],
        );
        let out = step(&mut b, &[Up]);
        assert!(out.is_empty(), "здоровье 1 и еда — выживаем: {out:?}");
        assert_eq!(b.snakes[0].health, MAX_HEALTH);
        assert_eq!(body(&b, "a"), [(1, 2), (1, 1), (1, 0), (1, 0)]);
        assert_eq!(b.snakes[0].length, 4);
        assert_eq!(b.food, [Coord::new(5, 5)]);
        // На следующем ходу хвост остаётся на месте один раз.
        step(&mut b, &[Up]);
        assert_eq!(body(&b, "a"), [(1, 3), (1, 2), (1, 1), (1, 0)]);
    }

    #[test]
    fn starvation_and_walls() {
        let mut b = board(
            vec![
                snake("hungry", &[(3, 3), (3, 2), (3, 1)], 1),
                snake("wall", &[(0, 5), (1, 5), (2, 5)], 50),
            ],
            &[],
        );
        let out = step(&mut b, &[Up, Left]);
        let causes: Vec<_> = out.iter().map(|e| (e.id.as_str(), e.cause)).collect();
        assert_eq!(
            causes,
            [("hungry", Cause::OutOfHealth), ("wall", Cause::Wall)]
        );
        assert!(b.snakes.is_empty());
    }

    #[test]
    fn head_to_head_longer_wins_equal_both_die() {
        let mut b = board(
            vec![
                snake("long", &[(2, 3), (1, 3), (0, 3), (0, 4)], 50),
                snake("short", &[(4, 3), (5, 3), (6, 3)], 50),
            ],
            &[],
        );
        let out = step(&mut b, &[Right, Left]);
        assert_eq!(
            out,
            [Elimination {
                id: "short".into(),
                cause: Cause::HeadCollision,
                by: Some("long".into()),
                length: 3,
            }]
        );
        assert_eq!(b.snakes.len(), 1);

        let mut b = board(
            vec![
                snake("a", &[(2, 3), (1, 3), (0, 3)], 50),
                snake("b", &[(4, 3), (5, 3), (6, 3)], 50),
            ],
            &[],
        );
        let out = step(&mut b, &[Right, Left]);
        assert_eq!(out.len(), 2, "равная длина — погибают обе");
        assert!(out.iter().all(|e| e.cause == Cause::HeadCollision));
    }

    #[test]
    fn both_eat_at_the_meeting_cell() {
        // Обе длины 3, в клетке встречи еда: её съедают обе и вырастают до 4 ещё до проверки
        // столкновения. Длины снова равны — погибают обе.
        let mut b = board(
            vec![
                snake("a", &[(2, 3), (1, 3), (0, 3)], 50),
                snake("b", &[(4, 3), (5, 3), (6, 3)], 50),
            ],
            &[(3, 3)],
        );
        assert_eq!(step(&mut b, &[Right, Left]).len(), 2);
    }

    #[test]
    fn body_collisions_self_and_other() {
        // a разворачивается в себя, c врезается в тело b.
        let mut b = board(
            vec![
                snake("a", &[(1, 1), (1, 0), (0, 0)], 50),
                snake("b", &[(4, 4), (4, 3), (4, 2), (4, 1)], 50),
                snake("c", &[(3, 3), (2, 3), (1, 3)], 50),
            ],
            &[],
        );
        // После хода тело b — (4,5) (4,4) (4,3) (4,2), а голова c приходит в (4,3).
        let out = step(&mut b, &[Down, Up, Right]);
        assert_eq!(
            out,
            [
                Elimination {
                    id: "a".into(),
                    cause: Cause::SelfCollision,
                    by: None,
                    length: 3,
                },
                Elimination {
                    id: "c".into(),
                    cause: Cause::SnakeCollision,
                    by: Some("b".into()),
                    length: 3,
                },
            ]
        );
    }

    #[test]
    fn snake_that_hit_the_wall_is_no_obstacle() {
        // b выходит за поле, а a в тот же ход встаёт туда, где было тело b: b уже не преграда.
        let mut b = board(
            vec![
                snake("a", &[(1, 2), (2, 2), (3, 2)], 50),
                snake("b", &[(0, 1), (0, 2), (0, 3), (0, 4)], 50),
            ],
            &[],
        );
        let out = step(&mut b, &[Left, Left]);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].id.as_str(), out[0].cause), ("b", Cause::Wall));
    }

    #[test]
    fn default_move_goes_straight() {
        assert_eq!(default_move(&snake("a", &[(2, 2), (1, 2)], 50)), Right);
        assert_eq!(default_move(&snake("a", &[(2, 2), (2, 2), (2, 2)], 50)), Up);
    }
}
