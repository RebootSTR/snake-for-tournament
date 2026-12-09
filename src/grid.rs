//! Сетка занятости с учётом времени.
//!
//! Для каждой клетки хранится, **через сколько ходов она освободится**:
//! 0 — свободна сейчас, а сегмент `i` тела длины `L` освобождается через `L - i` ходов
//! (хвост — через 1). Повторы сегментов после еды и на старте учитываются сами собой,
//! потому что берётся максимум.

use std::collections::VecDeque;

use crate::api::{Board, Coord};

/// Значение расстояния для недостижимой клетки.
pub const UNREACHABLE: u16 = u16::MAX;

#[derive(Debug, Clone)]
pub struct Grid {
    width: i32,
    height: i32,
    free_after: Vec<u16>,
}

impl Grid {
    /// Строит сетку. `delay(i)` — на сколько ходов позже освобождается змейка `board.snakes[i]`:
    /// 1, если она может вырасти в этот ход (съесть еду), иначе 0.
    pub fn build(board: &Board, delay: impl Fn(usize) -> u16) -> Self {
        let cells = (board.width.max(0) * board.height.max(0)) as usize;
        let mut grid = Grid {
            width: board.width,
            height: board.height,
            free_after: vec![0; cells],
        };
        for (si, snake) in board.snakes.iter().enumerate() {
            let len = snake.body.len();
            let extra = delay(si);
            for (i, &c) in snake.body.iter().enumerate() {
                if let Some(idx) = grid.index(c) {
                    let t = (len - i) as u16 + extra;
                    grid.free_after[idx] = grid.free_after[idx].max(t);
                }
            }
        }
        grid
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn cells(&self) -> usize {
        self.free_after.len()
    }

    pub fn in_bounds(&self, c: Coord) -> bool {
        c.x >= 0 && c.y >= 0 && c.x < self.width && c.y < self.height
    }

    pub fn index(&self, c: Coord) -> Option<usize> {
        self.in_bounds(c).then(|| (c.y * self.width + c.x) as usize)
    }

    pub fn coord(&self, idx: usize) -> Coord {
        let idx = idx as i32;
        Coord::new(idx % self.width, idx / self.width)
    }

    /// Через сколько ходов клетка освободится (0 — свободна сейчас). За полем — `u16::MAX`.
    pub fn free_after(&self, c: Coord) -> u16 {
        self.index(c).map_or(u16::MAX, |i| self.free_after[i])
    }

    /// Можно ли оказаться в клетке `c` через `turn` ходов от текущего момента.
    pub fn passable_at(&self, c: Coord, turn: u16) -> bool {
        self.index(c).is_some_and(|i| self.free_after[i] <= turn)
    }

    /// Кратчайшие расстояния в ходах от `start`, где мы окажемся через `start_turn` ходов.
    /// Клетка проходима, если к моменту прихода она уже освободится.
    /// Индекс — `Grid::index`, недостижимые клетки — `UNREACHABLE`.
    /// Сама `start` не проверяется: это забота вызывающего кода.
    pub fn distances(&self, start: Coord, start_turn: u16) -> Vec<u16> {
        let mut dist = vec![UNREACHABLE; self.cells()];
        let Some(s) = self.index(start) else {
            return dist;
        };
        dist[s] = 0;
        let mut queue = VecDeque::from([start]);
        while let Some(c) = queue.pop_front() {
            let d = dist[self.index(c).expect("в очереди только клетки поля")];
            for n in c.neighbors() {
                let Some(ni) = self.index(n) else { continue };
                if dist[ni] != UNREACHABLE || self.free_after[ni] > start_turn + d + 1 {
                    continue;
                }
                dist[ni] = d + 1;
                queue.push_back(n);
            }
        }
        dist
    }

    /// Сколько клеток достижимо из `start`, включая её саму: «простор» после хода.
    pub fn reachable_area(&self, start: Coord, start_turn: u16) -> usize {
        count_reachable(&self.distances(start, start_turn))
    }
}

/// Количество достижимых клеток в карте расстояний.
pub fn count_reachable(dist: &[u16]) -> usize {
    dist.iter().filter(|&&d| d != UNREACHABLE).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};

    #[test]
    fn tail_frees_after_one_turn_and_stacked_start_stays() {
        let gs = state(
            5,
            5,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![snake("op", &[(0, 4), (0, 4), (0, 4)], 100)],
            &[],
        );
        let grid = Grid::build(&gs.board, |_| 0);
        assert_eq!(grid.free_after(Coord::new(2, 0)), 1, "хвост");
        assert_eq!(grid.free_after(Coord::new(2, 2)), 3, "голова");
        assert_eq!(
            grid.free_after(Coord::new(0, 4)),
            3,
            "сложенная на старте змейка"
        );
        assert!(grid.passable_at(Coord::new(2, 0), 1));
        assert!(!grid.passable_at(Coord::new(2, 1), 1));
        assert!(!grid.passable_at(Coord::new(-1, 0), 99));
    }

    #[test]
    fn area_counts_cells_that_free_up_in_time() {
        // Мы свернулись в углу 3x3: тело освобождается по мере движения,
        // поэтому всё поле считается достижимым (заливка — оценка сверху).
        let gs = state(
            3,
            3,
            snake("me", &[(2, 0), (1, 0), (1, 1), (2, 1)], 90),
            vec![],
            &[],
        );
        let grid = Grid::build(&gs.board, |_| 0);
        assert!(grid.passable_at(Coord::new(2, 1), 1), "ход в свой хвост");
        assert_eq!(grid.reachable_area(Coord::new(2, 1), 1), 9);
    }

    #[test]
    fn area_stops_at_body_that_frees_too_late() {
        // Поле 5x1: длинный соперник занимает (2,0) ещё долго, справа от него нам не пройти.
        let gs = state(
            5,
            1,
            snake("me", &[(0, 0)], 90),
            vec![snake("op", &[(2, 0); 10], 100)],
            &[],
        );
        let grid = Grid::build(&gs.board, |_| 0);
        assert_eq!(grid.reachable_area(Coord::new(1, 0), 1), 2);
    }
}
