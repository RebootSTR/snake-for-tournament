//! Тактическая проверка дуэли. После обычной защиты можно проверить выход
//! при росте соперника и поискать победу против всех его ответов.

use std::cmp::Reverse;
use std::time::{Duration, Instant};

use crate::api::{Battlesnake, Board, Coord};
use crate::context::Context;
use crate::geometry::Direction;
use crate::sim;

/// Учитываем приход на клетку ровно к уходу сегмента. Старый хвост
/// уходит в любом случае, новая еда может задержать выход с третьего шага.
pub(super) fn tail_escape(ctx: &Context, planned: Direction) -> Option<Direction> {
    let cfg = &ctx.settings.safety;
    let depth = cfg.duel_tail_depth;
    let board = &ctx.state.board;
    if depth < 3 || board.snakes.len() != 2 || ctx.time_left().is_zero() {
        return None;
    }
    let rival = *ctx.opponents.first()?;
    let plan = ctx.move_info(planned);
    if !plan.legal
        || !rival
            .body
            .iter()
            .rev()
            .take(depth as usize)
            // И расстояние от клетки первого хода, и номер от хвоста
            // не включают первый шаг. Сравниваем их без сдвига.
            .enumerate()
            .any(|(i, &cell)| i >= 2 && usize::from(plan.distance_to(&ctx.grid, cell)) == i)
        || !ctx.good_moves().any(|m| m.dir != planned)
        || ctx.me.health
            <= i32::from(ctx.nearest_food_distance().unwrap_or(0))
                .saturating_add(ctx.settings.eat.health_margin)
    {
        return None;
    }
    let search = Search {
        me: board.snakes.iter().position(|s| s.id == ctx.me.id)?,
        deadline: ctx
            .deadline
            .min(Instant::now() + Duration::from_millis(cfg.duel_tail_budget_ms.into())),
    };
    if search.after(board, planned, depth, Goal::Growth)? {
        return None;
    }
    // Проверяем замену и на исходном поле на всей глубине обычной защиты.
    let mut alternatives = Direction::ALL;
    alternatives.sort_unstable_by_key(|&d| Reverse(ctx.move_info(d).space));
    for dir in alternatives {
        if dir != planned
            && ctx.good_moves().any(|m| m.dir == dir)
            && search.safe_after(
                board,
                dir,
                depth.max(cfg.duel_depth).max(cfg.duel_extend_depth),
            )?
            && search.after(board, dir, depth, Goal::Growth)?
            && Instant::now() < search.deadline
        {
            return Some(dir);
        }
    }
    None
}

pub(super) fn safer_move(ctx: &Context, planned: Direction, depth: u32) -> Option<Direction> {
    protect(
        ctx,
        planned,
        depth,
        ctx.deadline,
        ctx.settings.safety.duel_fallback_depth,
    )
}

/// Дополнительный поиск может заменить уже защищённый ход только при наличии
/// доказанного выхода на всю новую глубину. Более короткие линии здесь не нужны.
pub(super) fn extend(ctx: &Context, planned: Direction) -> Option<Direction> {
    let cfg = &ctx.settings.safety;
    if cfg.duel_extend_depth <= cfg.duel_depth
        || cfg.duel_depth == 0
        || !ctx.is_duel()
        || ctx.legal_moves().take(2).count() < 2
    {
        return None;
    }
    let budget = Duration::from_millis(cfg.duel_extend_budget_ms.into());
    protect(
        ctx,
        planned,
        cfg.duel_extend_depth,
        ctx.deadline.min(Instant::now() + budget),
        0,
    )
}

fn protect(
    ctx: &Context,
    planned: Direction,
    depth: u32,
    deadline: Instant,
    fallback: u32,
) -> Option<Direction> {
    let board = &ctx.state.board;
    if depth == 0 || board.snakes.len() != 2 || Instant::now() >= deadline {
        return None;
    }
    let me = board
        .snakes
        .iter()
        .position(|snake| snake.id == ctx.me.id)?;
    let search = Search { me, deadline };
    if search.safe_after(board, planned, depth)? {
        return None;
    }
    // Если есть несколько спасительных поворотов, предпочитаем больший простор.
    let mut alternatives = Direction::ALL;
    alternatives.sort_unstable_by_key(|&d| Reverse(ctx.move_info(d).space));
    for dir in alternatives {
        if dir != planned && search.safe_after(board, dir, depth)? {
            return (Instant::now() < deadline).then_some(dir);
        }
    }
    // Если на полной глубине спасения нет, сравниваем доступные сроки.
    // Безопасный путь на N ходов безопасен и на меньшей глубине, поэтому
    // двоичным поиском находим максимальную достижимую глубину.
    let mut low = fallback;
    if low == 0 || ctx.legal_moves().take(2).count() < 2 {
        return None;
    }
    let mut high = depth;
    let mut best = None;
    while low < high {
        let mid = low + (high - low) / 2;
        let mut candidate = None;
        for dir in
            std::iter::once(planned).chain(alternatives.into_iter().filter(|&d| d != planned))
        {
            if search.safe_after(board, dir, mid)? {
                candidate = Some(dir);
                break;
            }
        }
        if let Some(dir) = candidate {
            best = Some(dir);
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    best.filter(|&dir| dir != planned && Instant::now() < deadline)
}

/// Проверяем меньшие глубины первыми, чтобы не откладывать победу ещё на ход.
/// При равенстве, нехватке времени или отсутствии доказательства сохраняем план.
pub(super) fn winning_move(ctx: &Context, planned: Direction) -> Option<Direction> {
    let board = &ctx.state.board;
    let cfg = &ctx.settings.safety;
    if cfg.duel_win_depth == 0
        || board.snakes.len() != 2
        || ctx.time_left().is_zero()
        || ctx.legal_moves().take(2).count() < 2
        || (cfg.duel_win_only_pinned && !super::control::pinned(ctx))
    {
        return None;
    }
    let budget = Duration::from_millis(u64::from(cfg.duel_win_budget_ms));
    let search = Search {
        me: board
            .snakes
            .iter()
            .position(|snake| snake.id == ctx.me.id)?,
        deadline: ctx.deadline.min(Instant::now() + budget),
    };
    for depth in 1..=cfg.duel_win_depth {
        if search.rival_can_escape(board, depth)? {
            continue;
        }
        for dir in
            std::iter::once(planned).chain(Direction::ALL.into_iter().filter(|&d| d != planned))
        {
            if search.after(board, dir, depth, Goal::Win)? {
                return (dir != planned && Instant::now() < search.deadline).then_some(dir);
            }
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
enum Goal {
    Survive,
    /// На первом шаге допускаем появление еды рядом с головой соперника.
    Growth,
    Win,
}

struct Search {
    me: usize,
    deadline: Instant,
}

impl Search {
    /// После первого шага проверяем по одной новой порции в свободных
    /// клетках рядом с головой соперника. Мы увидим её до второго хода,
    /// поэтому продолжение выбираем отдельно для каждой позиции.
    fn with_new_food(&self, next: &mut Board, depth: u32) -> Option<bool> {
        for food in next.snakes[1 - self.me].head.neighbors() {
            if !inside(next, food)
                || next.food.contains(&food)
                || next.snakes.iter().any(|s| s.body.contains(&food))
            {
                continue;
            }
            next.food.push(food);
            let safe = self.can_continue(next, depth, Goal::Survive);
            next.food.pop();
            if !safe? {
                return Some(false);
            }
        }
        Some(true)
    }

    fn can_continue(&self, board: &Board, depth: u32, goal: Goal) -> Option<bool> {
        for candidate in Direction::ALL {
            if self.after(board, candidate, depth, goal)? {
                return Some(true);
            }
        }
        Some(false)
    }

    fn safe_after(&self, board: &Board, dir: Direction, depth: u32) -> Option<bool> {
        self.after(board, dir, depth, Goal::Survive)
    }

    // У соперника есть независимый от наших ходов путь. Этого достаточно,
    // чтобы исключить форсированную победу на данной глубине.
    fn rival_can_escape(&self, board: &Board, depth: u32) -> Option<bool> {
        let rival = Search {
            me: 1 - self.me,
            deadline: self.deadline,
        };
        let snake = &board.snakes[rival.me];
        if snake.health > depth as i32 {
            for cell in snake.head.neighbors() {
                if rival.open_route(board, cell, depth, 1, 0)? {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    /// Сначала фиксируем наше направление. После каждого ответа соперника
    /// выбираем продолжение заново. None прерывает весь поиск по дедлайну.
    fn after(&self, board: &Board, dir: Direction, depth: u32, goal: Goal) -> Option<bool> {
        if Instant::now() >= self.deadline {
            return None;
        }
        let me = self.me;
        let us = &board.snakes[me];
        let target = us.head.step(dir);
        let rival = &board.snakes[1 - me];
        let body = |snake: &Battlesnake, cell| {
            snake.body[..snake.body.len().saturating_sub(1)].contains(&cell)
        };
        let into_rival = body(rival, target);
        // Если сопернику грозит голод, его тело может исчезнуть до проверки
        // столкновений. При достаточном здоровье у него есть ответ на поле,
        // при котором занятый сегмент точно мешает нам.
        if !inside(board, target)
            || body(us, target)
            || (us.health <= 1 && !board.food.contains(&target))
            || (into_rival && rival.health > 1)
        {
            return Some(false);
        }
        if goal != Goal::Win
            && us.body.len() >= 2
            && us.health > depth as i32
            && self.open_route(board, target, depth, 1, 0)?
        {
            return Some(true);
        }
        for reply in Direction::ALL {
            // Если мы точно переживаем шаг, ответ в стену или тело уже
            // проигрывает. При возможной одновременной гибели нужен симулятор.
            let cell = rival.head.step(reply);
            if !into_rival && (!inside(board, cell) || body(us, cell) || body(rival, cell)) {
                continue;
            }
            let mut next = board.clone();
            let mut moves = [reply; 2];
            moves[me] = dir;
            if sim::step(&mut next, &moves).iter().any(|e| e.id == us.id) {
                return Some(false);
            }
            if next.snakes.len() == 2 {
                if depth == 1 {
                    if goal == Goal::Win {
                        return Some(false);
                    }
                    continue;
                }
                if goal == Goal::Growth {
                    if !self.with_new_food(&mut next, depth - 1)? {
                        return Some(false);
                    }
                    continue;
                }
                if goal == Goal::Win && self.rival_can_escape(&next, depth - 1)? {
                    return Some(false);
                }
                if !self.can_continue(&next, depth - 1, goal)? {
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
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use Direction::*;

    #[test]
    fn extend_keeps_the_exit_above_assorti() {
        // 48b46783, ход 18. После хода вниз Assorti идёт вдоль стены
        // на ряд выше нас. Угла достигаем ровно за 12 ходов.
        #[rustfmt::skip]
        let gs = state(11,11,snake("me",&[(0,2),(1,2),(1,1),(2,1),(2,0),(3,0)],93),
            vec![snake("Assorti",&[(2,4),(3,4),(4,4),(5,4)],84)], &[(1,0),(2,9)]);
        let mut cfg = Settings::default();
        cfg.safety.duel_depth = 12;
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(extend(&ctx, Down), None);
        // Проверяем результат поиска без зависимости от скорости debug-сборки.
        let deadline = Instant::now() + Duration::from_secs(5);
        let search = Search { me: 0, deadline };
        assert_eq!(search.safe_after(&gs.board, Down, 12), Some(true));
        assert_eq!(search.safe_after(&gs.board, Down, 13), Some(false));
        assert_eq!(protect(&ctx, Down, 13, deadline, 0), Some(Up));
        assert_eq!(protect(&ctx, Down, 13, Instant::now(), 0), None);
    }

    #[test]
    fn extend_rechecks_the_guarded_move_against_zmeika() {
        // 95214a85, ход 198. Защита уже изменила направление на влево.
        #[rustfmt::skip]
        let mut gs = state(11,11,snake("me",&[
            (5,1),(5,2),(5,3),(4,3),(4,2),(3,2),(2,2),(1,2),(0,2),(0,3),
            (1,3),(2,3),(3,3),(3,4),(3,5)
        ],91),vec![snake("Zmeika",&[
            (7,5),(6,5),(5,5),(5,6),(4,6),(3,6),(2,6),(2,5),(1,5),(0,5),(0,6),
            (1,6),(1,7),(2,7),(3,7),(3,8),(4,8),(5,8),(6,8),(7,8),(8,8),(8,8)
        ],100)],&[(10,0),(2,1)]);
        gs.board.snakes.swap(0, 1);
        let mut cfg = Settings::default();
        cfg.safety.duel_depth = 12;
        cfg.safety.duel_extend_depth = 13;
        cfg.safety.duel_extend_budget_ms = 100;
        let team = Team::default();
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(safer_move(&ctx, Down, 12), Some(Left));
        assert_eq!(extend(&ctx, Left), Some(Right));
        assert_eq!(extend(&ctx, Right), None);
        ctx.deadline = Instant::now();
        assert_eq!(extend(&ctx, Left), None);
    }

    #[test]
    fn finish_a_pin_even_when_shorter_than_frostbite() {
        // 5deb96dc, ход 250. Вниз можно жить, но мы отпускаем соперника.
        #[rustfmt::skip]
        let mut gs = state(11,11,snake("me",&[
            (1,7),(2,7),(3,7),(4,7),(4,6),(5,6),(5,5),(5,4),(5,3),(5,2),
            (5,1),(6,1),(7,1),(7,0),(6,0),(5,0),(4,0),(4,1),(4,1)
        ],100),vec![snake("FrostbiteA13",&[
            (6,4),(6,3),(6,2),(7,2),(8,2),(9,2),(9,3),(8,3),(8,4),(7,4),
            (7,5),(7,6),(7,7),(7,8),(7,9),(7,10),(6,10),(5,10),(4,10),(3,10),
            (2,10),(2,9),(3,9),(4,9),(5,9),(6,9),(6,8),(5,8)
        ],74)],&[(1,1),(0,1),(2,4),(0,4)]);
        gs.board.snakes.swap(0, 1);
        let mut cfg = Settings::default();
        cfg.safety.duel_win_depth = 9;
        cfg.safety.duel_win_only_pinned = true;
        cfg.safety.duel_win_budget_ms = 500;
        cfg.control.duel_pin_weight = 24.0;
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        let scores = crate::rollout::control::pin(&ctx).unwrap();
        assert!(scores[Up as usize] > scores[Down as usize]);
        assert_eq!(winning_move(&ctx, Down), Some(Up));
        assert_eq!(winning_move(&ctx, Up), None);
        cfg.control.duel_pin_ratio = 0.25;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert!(crate::rollout::control::pin(&ctx).is_none());
        assert_eq!(winning_move(&ctx, Down), None);
        cfg.safety.duel_win_only_pinned = false;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(winning_move(&ctx, Down), Some(Up));
        cfg.control.duel_pin_ratio = 1.0;
        gs.you.health = 2;
        gs.board.snakes[1].health = 2;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert!(crate::rollout::control::pin(&ctx).is_none());
        assert_eq!(winning_move(&ctx, Down), None);
    }

    #[test]
    fn keep_a_second_exit_when_alphapvp_may_grow() {
        // 12330060, ход 544. Еды в (6,0) на этом поле ещё нет.
        #[rustfmt::skip]
        let mut gs = state(11,11,snake("me",&[
            (3,9),(2,9),(1,9),(0,9),(0,8),(0,7),(0,6),(0,5),(0,4),(0,3),
            (1,3),(2,3),(2,2),(2,1),(2,0),(3,0),(3,1),(3,2),(3,3),(3,4),
            (2,4),(1,4),(1,5),(2,5),(2,6),(2,7),(2,8),(3,8),(3,7),(3,6),
            (3,5),(4,5),(4,6),(5,6),(5,5),(5,4),(6,4)
        ],95),vec![snake("AlphaPVP",&[
            (6,8),(6,9),(7,9),(8,9),(8,8),(8,7),(8,6),(9,6),(9,5),(9,4),
            (9,3),(9,2),(9,1),(9,0),(10,0),(10,1),(10,2),(10,3),(10,4),(10,5),
            (10,6),(10,7),(9,7),(9,8),(10,8),(10,9),(9,9),(9,10),(8,10),(7,10),
            (6,10),(5,10),(5,9),(4,9)
        ],83)],&[(0,10),(3,10)]);
        let mut cfg = Settings::default();
        cfg.safety.duel_depth = 12;
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(tail_escape(&ctx, Right), None);
        cfg.safety.duel_tail_depth = 12;
        cfg.safety.duel_tail_budget_ms = 500;
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        ctx.deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(tail_escape(&ctx, Right), Some(Up));
        ctx.deadline = Instant::now();
        assert_eq!(tail_escape(&ctx, Right), None);
        gs.you.health = 2;
        gs.board.snakes[0].health = 2;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(tail_escape(&ctx, Right), None);
        gs.you.health = 95;
        gs.board.snakes[0].health = 95;
        gs.board
            .snakes
            .push(snake("third", &[(1, 0), (1, 1), (1, 2)], 90));
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(tail_escape(&ctx, Right), None);
        assert!(!crate::rollout::control::pinned(&ctx));
    }

    #[test]
    fn pruning_matches_simulator_even_when_the_opponent_starves_or_tails_overlap() {
        let search = Search {
            me: 0,
            deadline: Instant::now() + Duration::from_secs(5),
        };
        for health in [1, 50] {
            for other in [1, 50] {
                for food in [vec![], vec![(0, 1)], vec![(3, 2)], vec![(0, 1), (3, 2)]] {
                    for tail in [(2, 0), (2, 1)] {
                        let b = state(
                            4,
                            4,
                            snake("me", &[(1, 1), (1, 2), (0, 2)], health),
                            vec![snake("other", &[(3, 1), (2, 1), tail], other)],
                            &food,
                        )
                        .board;
                        for dir in Direction::ALL {
                            let mut live = true;
                            let mut win = true;
                            for reply in Direction::ALL {
                                let mut next = b.clone();
                                sim::step(&mut next, &[dir, reply]);
                                let alive = next.snakes.iter().any(|s| s.id == "me");
                                live &= alive;
                                win &= alive && next.snakes.len() == 1;
                            }
                            assert_eq!(search.safe_after(&b, dir, 1), Some(live));
                            assert_eq!(search.after(&b, dir, 1, Goal::Win), Some(win));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn leave_the_wall_before_tensor_terror_zero_cuts_off_the_exit() {
        // 82e2b63b, ход 46. Вверх проходим семь шагов, но соперник
        // занимает соседний ряд и сопровождает нас до угла.
        #[rustfmt::skip]
        let gs = state(
            11, 11,
            snake("me", &[(10,2),(10,1),(10,0),(9,0),(9,1),(8,1)], 98),
            vec![snake("op", &[(7,3),(7,4),(7,5),(7,6),(7,7),(6,7),(5,7),(4,7)], 96)],
            &[(2,10),(3,7)],
        );
        let mut ctx = Context::new(&gs, Instant::now());
        ctx.deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(safer_move(&ctx, Up, 7), None);
        assert_eq!(safer_move(&ctx, Up, 12), Some(Left));
        assert_eq!(safer_move(&ctx, Left, 12), None);
    }

    #[test]
    fn take_the_vacating_tail_when_both_rollouts_predict_a_loss() {
        // 3a2a71e8, ход 179. Две линии заканчиваются гибелью на шаге 10,
        // но после шага вправо можно сменить план и пережить 12 ходов.
        #[rustfmt::skip]
        let gs = state(11, 11, snake("me", &[
            (9,8),(9,7),(9,6),(9,5),(9,4),(9,3),(9,2),
            (10,2),(10,3),(10,4),(10,5),(10,6),(10,7),(10,8)
        ],96), vec![snake("op", &[
            (6,1),(5,1),(5,2),(5,3),(5,4),(6,4),(6,5),(7,5),(7,6),(7,7),
            (7,8),(7,9),(7,10),(8,10),(8,9),(8,8),(8,7),(8,6),(8,5)
        ],86)], &[(3,8),(3,6),(6,2)]);
        let mut ctx = Context::new(&gs, Instant::now());
        ctx.deadline = Instant::now() + Duration::from_secs(5);
        assert_eq!(safer_move(&ctx, Up, 12), Some(Right));
        assert_eq!(safer_move(&ctx, Right, 12), None);
    }

    #[test]
    fn finish_the_pin_instead_of_giving_knotwind_an_exit() {
        // 83bd64a6, ход 262. Вниз можно выжить, но только влево можно выиграть за 9.
        #[rustfmt::skip]
        let gs = state(11,11,snake("me",&[
            (3,1),(3,2),(3,3),(4,3),(4,2),(5,2),(5,3),(5,4),(4,4),
            (4,5),(4,6),(5,6),(5,5),(6,5),(6,6),(6,7),(5,7),(5,8),
            (6,8),(7,8),(7,7),(8,7),(8,6),(7,6),(7,5)
        ],88),vec![snake("Knotwind",&[
            (1,3),(1,4),(2,4),(2,5),(2,6),(2,7),(2,8),(1,8),(1,7),
            (0,7),(0,8),(0,9),(1,9),(2,9),(2,10),(3,10),(4,10),(4,9),
            (4,8),(4,7),(3,7)
        ],94)],&[(10,2),(4,0),(1,1)]);
        let team = crate::team::Team::default();
        let mut cfg = crate::settings::Settings::default();
        cfg.safety.duel_win_budget_ms = 500;
        for (depth, expected) in [(0, None), (8, None), (9, Some(Left))] {
            cfg.safety.duel_win_depth = depth;
            let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
            assert_eq!(winning_move(&ctx, Down), expected);
            assert_eq!(winning_move(&ctx, Left), None);
            ctx.deadline = Instant::now();
            assert_eq!(winning_move(&ctx, Down), None);
        }
    }

    #[test]
    fn contested_meal_must_not_be_a_draw() {
        let mut gs = state(
            5,
            5,
            snake("me", &[(3, 4), (3, 3), (3, 2)], 5),
            vec![snake("other", &[(4, 3), (4, 2), (4, 1)], 1)],
            &[(4, 4)],
        );
        let mut cfg = crate::settings::Settings::default();
        cfg.safety.duel_win_depth = 1;
        let team = crate::team::Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(winning_move(&ctx, Left), None);
        gs.you.body.push(Coord::new(3, 1));
        gs.you.length += 1;
        gs.board.snakes[0] = gs.you.clone();
        gs.board.snakes.swap(0, 1);
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(winning_move(&ctx, Left), Some(Right));
    }

    #[test]
    fn best_shorter_line_preserves_tempo_against_vesper() {
        // 9e7005f0, ход 124. На 12 ходов пути нет, вверх есть 11, вниз только 7.
        #[rustfmt::skip]
        let gs = state(11,11,snake("me",&[
            (7,1),(6,1),(6,0),(5,0),(4,0),(3,0),(2,0),(2,1),
            (2,2),(3,2),(3,1),(4,1),(4,2),(4,3)
        ],90),vec![snake("vesper",&[
            (5,3),(5,4),(5,5),(5,6),(4,6),(3,6),(3,5),(2,5),
            (2,4),(1,4),(0,4),(0,5),(0,6),(0,7),(0,8)
        ],84)],&[(9,0),(4,9),(0,1)]);
        let mut cfg = crate::settings::Settings::default();
        cfg.safety.duel_depth = 12;
        let team = crate::team::Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(safer_move(&ctx, Down, 12), None);
        cfg.safety.duel_fallback_depth = 5;
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert_eq!(safer_move(&ctx, Down, 12), Some(Up));
        assert_eq!(safer_move(&ctx, Up, 12), None);
        ctx.deadline = Instant::now();
        assert_eq!(safer_move(&ctx, Down, 12), None);
    }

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
