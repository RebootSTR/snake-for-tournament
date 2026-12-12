//! Защита в дуэли. Меняем выбранное направление, только если соперник
//! может принудительно нас убить и найдено безопасное продолжение.

use std::cmp::Reverse;
use std::time::Instant;

use crate::api::{Board, Coord};
use crate::context::Context;
use crate::geometry::Direction;
use crate::sim;

pub(super) fn safer_move(ctx: &Context, planned: Direction, depth: u32) -> Option<Direction> {
    let board = &ctx.state.board;
    if depth == 0 || board.snakes.len() != 2 || ctx.time_left().is_zero() {
        return None;
    }
    let me = board
        .snakes
        .iter()
        .position(|snake| snake.id == ctx.me.id)?;
    let search = Search {
        me,
        deadline: ctx.deadline,
    };
    if search.safe_after(board, planned, depth)? {
        return None;
    }
    // Если есть несколько спасительных поворотов, предпочитаем больший простор.
    let mut alternatives = Direction::ALL;
    alternatives.sort_unstable_by_key(|&d| Reverse(ctx.move_info(d).space));
    for dir in alternatives {
        if dir != planned && search.safe_after(board, dir, depth)? {
            return (!ctx.time_left().is_zero()).then_some(dir);
        }
    }
    None
}

struct Search {
    me: usize,
    deadline: Instant,
}

impl Search {
    /// Сначала фиксируем наше направление. После каждого ответа соперника
    /// выбираем продолжение заново. None прерывает весь поиск по дедлайну.
    fn safe_after(&self, board: &Board, dir: Direction, depth: u32) -> Option<bool> {
        if Instant::now() >= self.deadline {
            return None;
        }
        let me = self.me;
        let us = &board.snakes[me];
        let target = us.head.step(dir);
        if !inside(board, target) || us.body[..us.body.len().saturating_sub(1)].contains(&target) {
            return Some(false);
        }
        if us.body.len() >= 2
            && us.health > depth as i32
            && self.open_route(board, target, depth, 1, 0)?
        {
            return Some(true);
        }
        for reply in Direction::ALL {
            let mut next = board.clone();
            let mut moves = [reply; 2];
            moves[me] = dir;
            if sim::step(&mut next, &moves).iter().any(|e| e.id == us.id) {
                return Some(false);
            }
            if depth > 1 && next.snakes.len() == 2 {
                let mut found = false;
                for candidate in Direction::ALL {
                    if self.safe_after(&next, candidate, depth - 1)? {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Some(false);
                }
            }
        }
        Some(true)
    }

    /// Достаточное условие выживания — путь по разным свободным клеткам, к которым
    /// соперник не успевает даже по прямой. При сомнении остаётся полный перебор.
    fn open_route(
        &self,
        board: &Board,
        cell: Coord,
        depth: u32,
        turn: u32,
        visited: u128,
    ) -> Option<bool> {
        if !inside(board, cell) || board.snakes[1 - self.me].head.manhattan(cell) <= turn {
            return Some(false);
        }
        // Стандартное поле целиком помещается в одну маску. За её границами
        // оставляем доказательство безопасности симулятору.
        let index = cell.y as u64 * board.width as u64 + cell.x as u64;
        if index >= u64::from(u128::BITS) {
            return Some(false);
        }
        let bit = 1u128 << index;
        if visited & bit != 0 || board.snakes.iter().any(|snake| snake.body.contains(&cell)) {
            return Some(false);
        }
        if turn == depth {
            return Some(true);
        }
        if Instant::now() >= self.deadline {
            return None;
        }
        for next in cell.neighbors() {
            if self.open_route(board, next, depth, turn + 1, visited | bit)? {
                return Some(true);
            }
        }
        Some(false)
    }
}

fn inside(board: &Board, cell: Coord) -> bool {
    cell.x >= 0 && cell.y >= 0 && cell.x < board.width && cell.y < board.height
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};
    use Direction::*;

    #[test]
    fn longer_attacker_must_leave_a_way_out() {
        // 14d702ea, ход 294. Атака влево заходит между телами.
        // На третьем ходу ещё живы, но соперник может закрыть выход.
        let me = snake(
            "me",
            &[
                (7, 3),
                (7, 2),
                (6, 2),
                (6, 1),
                (5, 1),
                (4, 1),
                (4, 2),
                (4, 3),
                (3, 3),
                (3, 4),
                (3, 5),
                (2, 5),
                (2, 4),
                (2, 3),
                (2, 2),
                (3, 2),
                (3, 1),
                (3, 0),
                (4, 0),
                (5, 0),
                (6, 0),
                (7, 0),
                (8, 0),
                (9, 0),
                (10, 0),
            ],
            88,
        );
        let enemy = snake(
            "Knotwind",
            &[
                (8, 6),
                (8, 5),
                (8, 4),
                (7, 4),
                (7, 5),
                (6, 5),
                (5, 5),
                (5, 6),
                (5, 7),
                (4, 7),
                (3, 7),
                (3, 6),
                (4, 6),
                (4, 5),
                (4, 4),
                (5, 4),
                (6, 4),
                (6, 3),
            ],
            73,
        );
        let mut gs = state(11, 11, me, vec![enemy], &[(1, 2), (4, 8)]);
        gs.board.snakes.swap(0, 1);
        let mut ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Left, 3), None);
        assert_eq!(safer_move(&ctx, Left, 7), Some(Right));
        assert_eq!(safer_move(&ctx, Right, 7), None);
        ctx.deadline = Instant::now();
        assert_eq!(safer_move(&ctx, Left, 7), None);
    }

    #[test]
    fn food_is_necessary_on_last_health_even_in_open_space() {
        let mut gs = state(
            11,
            11,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 1),
            vec![snake("other", &[(8, 8), (8, 9), (8, 10)], 90)],
            &[(1, 2)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Right, 0), None);
        assert_eq!(safer_move(&ctx, Right, 3), Some(Left));
        gs.board.food.clear();
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Right, 3), None);
    }

    #[test]
    fn winning_now_is_safe_even_without_a_next_move() {
        // Голодный соперник может только съесть общую еду и проиграть
        // столкновение голов или умереть от голода. Вправо у нас стенка за едой.
        let gs = state(
            5,
            5,
            snake("me", &[(3, 4), (3, 3), (3, 2), (3, 1)], 3),
            vec![snake("other", &[(4, 3), (4, 2), (4, 1)], 1)],
            &[(4, 4)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Right, 7), None);
    }

    #[test]
    fn eating_frees_the_tail_but_stacked_segments_block_it() {
        let mut gs = state(
            5,
            5,
            snake("me", &[(0, 1), (0, 0), (1, 0)], 50),
            vec![snake("other", &[(3, 1), (2, 1), (1, 1)], 10)],
            &[(4, 1)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Right, 1), None);
        gs.board.snakes[1].body.push(Coord::new(1, 1));
        gs.board.snakes[1].length += 1;
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Right, 1), Some(Up));
    }
}
