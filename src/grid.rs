//! Сетка занятости с учётом времени.
//!
//! Для каждой клетки хранится, **через сколько ходов она освободится**:
//! 0 — свободна сейчас, а сегмент `i` тела длины `L` освобождается через `L - i` ходов
//! (хвост — через 1). Повторы сегментов после еды и на старте учитываются сами собой,
//! потому что берётся максимум.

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
    /// 1, если она может вырасти в этот ход, иначе 0. Крайний сегмент уходит
    /// в любом случае, а при еде дублируется следующий за ним.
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
                    let turns = (len - i) as u16;
                    let t = if turns == 1 { turns } else { turns + extra };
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
        self.flood(start, start_turn, self.cells()).0
    }

    /// Хватает ли места: останавливаем заливку, как только нашли нужное число клеток.
    pub(crate) fn has_space(&self, start: Coord, start_turn: u16, needed: usize) -> bool {
        needed <= self.cells() && self.flood(start, start_turn, needed).1 >= needed
    }

    fn flood(&self, start: Coord, start_turn: u16, limit: usize) -> (Vec<u16>, usize) {
        let mut dist = vec![UNREACHABLE; self.cells()];
        let Some(s) = self.index(start) else {
            return (dist, 0);
        };
        dist[s] = 0;
        let mut queue = Vec::with_capacity(limit);
        queue.push(s);
        let mut front = 0;
        while let Some(&c) = queue.get(front) {
            if queue.len() >= limit {
                break;
            }
            front += 1;
            let d = dist[c];
            for n in self.coord(c).neighbors() {
                let Some(ni) = self.index(n) else { continue };
                if dist[ni] != UNREACHABLE || self.free_after[ni] > start_turn + d + 1 {
                    continue;
                }
                dist[ni] = d + 1;
                queue.push(ni);
            }
        }
        (dist, queue.len())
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

/// Территория каждой змейки (`SPEC.md`, раздел 3.5): сколько клеток она займёт раньше всех,
/// если все змейки одновременно пойдут во все стороны. Индекс — как в `board.snakes`.
///
/// Клетки тел освобождаются по мере ухода хвостов (никто не ест). Если до клетки дошли
/// одновременно, она достаётся самой длинной из пришедших, а при равной длине — никому.
/// Дальше змейка расходится только из своих клеток. Клетки голов не считаются.
pub fn territory(board: &Board) -> Vec<usize> {
    let grid = Grid::build(board, |_| 0);
    territory_on(board, &grid)
}

pub(crate) fn territory_on(board: &Board, grid: &Grid) -> Vec<usize> {
    claims(board, grid).count
}

/// Результаты той же заливки для оценки подходов к еде и центру.
/// Головы принадлежат своим змейкам с нулевого хода, но в count не входят.
pub(crate) struct Claims {
    pub count: Vec<usize>,
    pub owner: Vec<Option<usize>>,
    pub time: Vec<u16>,
}

pub(crate) fn claims(board: &Board, grid: &Grid) -> Claims {
    let lengths: Vec<usize> = board.snakes.iter().map(|s| s.body.len()).collect();
    let mut time = vec![UNREACHABLE; grid.cells()];
    // Владелец клетки и длина самой длинной змейки, которая пришла в неё первой.
    let mut owner: Vec<Option<usize>> = vec![None; grid.cells()];
    let mut best_len = vec![0usize; grid.cells()];
    let mut frontier = Vec::new();
    for (si, s) in board.snakes.iter().enumerate() {
        if let Some(i) = grid.index(s.head) {
            time[i] = 0;
            owner[i] = Some(si);
            best_len[i] = lengths[si];
            frontier.push(i);
        }
    }
    let mut count = vec![0; board.snakes.len()];
    let mut t = 0u16;
    let mut next = Vec::new();
    while !frontier.is_empty() {
        for &c in &frontier {
            let Some(si) = owner[c] else { continue };
            for n in grid.coord(c).neighbors() {
                let Some(ni) = grid.index(n) else { continue };
                if grid.free_after[ni] > t + 1 {
                    continue;
                }
                if time[ni] == UNREACHABLE {
                    time[ni] = t + 1;
                    owner[ni] = Some(si);
                    best_len[ni] = lengths[si];
                    next.push(ni);
                } else if time[ni] == t + 1 && owner[ni] != Some(si) {
                    if lengths[si] > best_len[ni] {
                        owner[ni] = Some(si);
                        best_len[ni] = lengths[si];
                    } else if lengths[si] == best_len[ni] {
                        owner[ni] = None;
                    }
                }
            }
        }
        for &c in &next {
            if let Some(si) = owner[c] {
                count[si] += 1;
            }
        }
        std::mem::swap(&mut frontier, &mut next);
        next.clear();
        t += 1;
    }
    Claims { count, owner, time }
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

    #[test]
    fn territory_splits_by_who_comes_first_and_ties_go_to_the_longer() {
        // Коридор 7x1, головы на краях. Клетки 1–2 наши, 4–5 соперника, средняя 3 — ничья.
        let corridor = |op_len: usize| {
            state(
                7,
                1,
                snake("me", &[(0, 0)], 90),
                vec![snake("op", &vec![(6, 0); op_len], 90)],
                &[],
            )
        };
        assert_eq!(territory(&corridor(1).board), [2, 2], "равная длина");
        assert_eq!(
            territory(&corridor(3).board),
            [2, 3],
            "длиннее — забирает ничью"
        );
    }

    #[test]
    fn territory_does_not_pass_through_contested_cells() {
        // Соперник той же длины стоит в двух клетках от нас: клетка между нами ничья,
        // и всё, что за ним, — его, хотя заливка от нас дошла бы до конца коридора.
        let gs = state(
            7,
            1,
            snake("me", &[(0, 0)], 90),
            vec![snake("op", &[(2, 0)], 90)],
            &[],
        );
        assert_eq!(territory(&gs.board), [0, 4]);
    }
}
