//! Короткий тактический расчёт без прогноза: перебираем ответы одной змейки.

use std::cell::OnceCell;

use crate::api::{Battlesnake, Board};
use crate::geometry::Direction;
use crate::grid::{self, Grid};
use crate::sim;

pub(crate) struct Tactics<'a> {
    board: &'a Board,
    grid: Grid,
    straight: OnceCell<Vec<Direction>>,
    territory: OnceCell<Vec<usize>>,
}

impl<'a> Tactics<'a> {
    pub(crate) fn new(board: &'a Board, grid: Grid) -> Self {
        Self {
            board,
            grid,
            straight: OnceCell::new(),
            territory: OnceCell::new(),
        }
    }

    pub(crate) fn territory(&self, snake: &Battlesnake) -> usize {
        let counts = self
            .territory
            .get_or_init(|| grid::territory_on(self.board, &self.grid));
        area(self.board, counts, &snake.id).map_or(0, |(count, _)| count)
    }

    pub(crate) fn legal_moves(&self, snake: &Battlesnake) -> impl Iterator<Item = Direction> {
        Direction::ALL
            .into_iter()
            .filter(|&dir| self.grid.passable_at(snake.head.step(dir), 1))
    }

    /// Делаем наш ход и перебираем ответы `rival`. Остальные идут прямо, а если там
    /// стена или тело — первым легальным ходом. Если ходов нет, движутся как при таймауте.
    pub(crate) fn replies(
        &self,
        me: &Battlesnake,
        dir: Direction,
        rival: Option<&Battlesnake>,
    ) -> impl Iterator<Item = Board> {
        let index = |s: &Battlesnake| self.board.snakes.iter().position(|o| o.id == s.id);
        let me = index(me);
        let rival = rival.and_then(index);
        let legal: Vec<_> = rival
            .into_iter()
            .flat_map(|i| self.legal_moves(&self.board.snakes[i]))
            .collect();
        let fallback = legal.is_empty().then_some(None);
        let mut moves = self
            .straight
            .get_or_init(|| {
                self.board
                    .snakes
                    .iter()
                    .map(|s| {
                        let forward = sim::default_move(s);
                        if self.grid.passable_at(s.head.step(forward), 1) {
                            forward
                        } else {
                            self.legal_moves(s).next().unwrap_or(forward)
                        }
                    })
                    .collect()
            })
            .clone();
        legal
            .into_iter()
            .map(Some)
            .chain(fallback)
            .filter_map(move |reply| {
                moves[me?] = dir;
                if let Some((i, d)) = rival.zip(reply) {
                    moves[i] = d;
                }
                let mut board = self.board.clone();
                sim::step(&mut board, &moves);
                Some(board)
            })
    }
}

/// Территория и длина выжившей змейки по индексам поля после симуляции.
pub(crate) fn area(board: &Board, counts: &[usize], id: &str) -> Option<(usize, usize)> {
    board
        .snakes
        .iter()
        .zip(counts)
        .find(|(s, _)| s.id == id)
        .map(|(s, &n)| (n, s.length))
}

/// Есть ли ход с местом под свою длину и без встречи с головой не короче своей.
/// Используется и для защиты, и для проверки мата (тогда `id` — жертва).
pub(crate) fn has_exit(board: &Board, id: &str) -> bool {
    let Some(snake) = board.snakes.iter().find(|s| s.id == id) else {
        return false;
    };
    let grid = Grid::build(board, |_| 0);
    snake.head.neighbors().into_iter().any(|cell| {
        grid.passable_at(cell, 1)
            && (snake.health > 1 || board.food.contains(&cell))
            && !board
                .snakes
                .iter()
                .any(|o| o.id != id && o.length >= snake.length && o.head.is_adjacent(cell))
            && grid.has_space(cell, 1, snake.length)
    })
}
