//! Оценка роста в дуэли. Для каждого первого хода и ответа ищем цепочку
//! порций на одном пути каждой змейки по её части поля.

use super::{group, position};
use crate::api::Board;
use crate::context::Context;
use crate::grid::{self, Grid};
use crate::settings::ControlSettings;
use crate::tactics;
use std::time::{Duration, Instant};

pub(super) fn bonuses(ctx: &Context) -> Option<[f64; 4]> {
    let c = &ctx.settings.control;
    let board = &ctx.state.board;
    if (c.duel_chain_weight == 0.0 && c.duel_chain_capture == 0.0)
        || !ctx.is_duel()
        || !ctx.allies.is_empty()
        || board.food.len() < 2
        || position::hungry(ctx)
        || ctx.tactics.territory(ctx.me) < ctx.me.length
    {
        return None;
    }
    let deadline = ctx
        .deadline
        .min(Instant::now() + Duration::from_millis(c.duel_chain_budget_ms.into()));
    let mut moves = ctx.good_moves().peekable();
    let first = moves.next()?;
    moves.peek()?;
    let me = board.snakes.iter().position(|s| s.id == ctx.me.id)?;
    let grid = Grid::build(board, |_| 0);
    let limit = f64::from(c.duel_chain_limit);
    let lead = ctx.me.length as f64 - ctx.longest_opponent() as f64;
    let target = ctx.settings.eat.length_lead.max(1) as f64;
    let maximum = c.duel_chain_weight + c.duel_chain_capture;
    let mut scores = [0.0; 4];
    let mut low = maximum;
    let mut high = 0.0_f64;
    let mut has_chain = false;
    for m in std::iter::once(first).chain(moves) {
        let mut worst = maximum;
        for next in group::replies(board, &grid, me, m.dir) {
            if Instant::now() >= deadline {
                return None;
            }
            if next.snakes.len() < 2 {
                if next.snakes.first().is_none_or(|s| s.id != ctx.me.id) {
                    worst = 0.0;
                    break;
                }
                continue;
            }
            let space = Grid::build(&next, |_| 0);
            let claims = grid::claims(&next, &space);
            if claims.count[me] < next.snakes[me].length || !tactics::has_exit(&next, &ctx.me.id) {
                worst = 0.0;
                break;
            }
            let route = Route {
                board: &next,
                grid: &space,
                claims: &claims,
                cfg: c,
                deadline,
            };
            let us = route.meals(me, m.eats)?;
            let them = route.meals(
                1 - me,
                next.snakes[1 - me].length > board.snakes[1 - me].length,
            )?;
            let chain = us >= 2 || them >= 2;
            has_chain |= chain;
            // Рост сверх желаемого отрыва бесполезен, пока соперник не догоняет.
            let without_food = lead - f64::from(them);
            let after = without_food + f64::from(us);
            let change = after.min(target) - lead.min(target);
            let mut value = (limit + change) * c.duel_chain_weight / (2.0 * limit);
            // Иначе один и тот же кусок можно откладывать каждый ход, пока
            // соперник ест на другом фланге. Требуем и выход после еды.
            if chain && m.eats && us > 0 && without_food < target {
                value += c.duel_chain_capture;
            }
            worst = worst.min(value);
        }
        scores[m.dir as usize] = worst;
        low = low.min(worst);
        high = high.max(worst);
    }
    (has_chain && high > low && Instant::now() < deadline)
        .then(|| scores.map(|value| (value - low).max(0.0)))
}

struct Route<'a> {
    board: &'a Board,
    grid: &'a Grid,
    claims: &'a grid::Claims,
    cfg: &'a ControlSettings,
    deadline: Instant,
}

impl Route<'_> {
    // Время захвата строго растёт. Повторно съесть порцию или пересечь
    // собственный новый след нельзя. В одной клетке сохраняем разные значения
    // прироста, так как они по-разному задерживают освобождение хвоста.
    fn meals(&self, side: usize, first: bool) -> Option<u16> {
        let snake = &self.board.snakes[side];
        let mut seen = vec![0u16; self.grid.cells()];
        let mut queue = vec![(snake.head, 0u16, 0u16)];
        let mut best = 0;
        let mut front = 0;
        while let Some(&(head, turn, eaten)) = queue.get(front) {
            if Instant::now() >= self.deadline {
                return None;
            }
            front += 1;
            let step = turn + 1;
            for cell in head.neighbors() {
                let Some(i) = self.grid.index(cell) else {
                    continue;
                };
                if self.claims.owner[i] != Some(side) || self.claims.time[i] != step {
                    continue;
                }
                // Первый одновременный ход уже смоделирован. Дальше каждая
                // съеденная порция задерживает ещё не ушедшие сегменты на ход.
                if eaten > 0
                    && self.grid.free_after(cell) + eaten > step
                    && snake.body.contains(&cell)
                {
                    continue;
                }
                let food = self.board.food.contains(&cell);
                if eaten == 0
                    && i32::from(step) >= snake.health
                    && !(food && i32::from(step) == snake.health)
                {
                    continue;
                }
                // Засчитываем порцию только с выходом. Этот дополнительный
                // шаг может быть за горизонтом, еду на нём уже не считаем.
                best = best.max(eaten + u16::from(first));
                if best == self.cfg.duel_chain_limit {
                    return Some(best);
                }
                let count = eaten + u16::from(food);
                if step >= self.cfg.duel_chain_horizon
                    || self.claims.count[side] < snake.length + usize::from(count)
                    || seen[i] & (1 << count) != 0
                {
                    continue;
                }
                seen[i] |= 1 << count;
                queue.push((cell, step, count));
            }
        }
        Some(best)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::GameState;
    use crate::geometry::Direction::*;
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};

    fn settings() -> Settings {
        let mut cfg = Settings::default();
        cfg.control.duel_chain_weight = 16.0;
        cfg.control.duel_chain_capture = 4.0;
        cfg.control.duel_chain_budget_ms = 100;
        cfg
    }

    fn count(gs: &GameState, side: usize, horizon: u16, limit: u16) -> u16 {
        let mut cfg = settings().control;
        cfg.duel_chain_horizon = horizon;
        cfg.duel_chain_limit = limit;
        let grid = Grid::build(&gs.board, |_| 0);
        let claims = grid::claims(&gs.board, &grid);
        Route {
            board: &gs.board,
            grid: &grid,
            claims: &claims,
            cfg: &cfg,
            deadline: Instant::now() + Duration::from_secs(1),
        }
        .meals(side, false)
        .unwrap()
    }

    #[test]
    fn meals_must_share_a_path_and_allow_an_exit() {
        let field = |food: &[(i32, i32)], health| {
            state(
                11,
                11,
                snake("me", &[(3, 3), (3, 2), (3, 1)], health),
                vec![snake("other", &[(9, 9), (9, 8), (9, 7)], 90)],
                food,
            )
        };
        let fork = field(&[(2, 3), (4, 3)], 90);
        assert_eq!(count(&fork, 0, 3, 4), 1);
        let line = field(&[(4, 3), (5, 3), (6, 3)], 1);
        // Первый шаг уже сделан. На первом шаге продолжения можно поесть
        // даже с единицей здоровья, а затем дойти до следующей порции.
        assert_eq!(count(&line, 0, 2, 4), 1);
        assert_eq!(count(&line, 0, 3, 4), 2);
        assert_eq!(count(&line, 0, 4, 4), 3);
        assert_eq!(count(&line, 0, 4, 2), 2);
        assert_eq!(count(&line, 1, 8, 4), 0);
        assert_eq!(count(&field(&[(5, 3), (6, 3)], 1), 0, 4, 4), 0);
        assert_eq!(count(&field(&[(0, 1), (0, 0)], 90), 0, 8, 4), 1);
    }

    #[test]
    fn own_growth_closes_the_only_exit_from_a_corner() {
        let gs = state(
            11,
            11,
            snake("me", &[(1, 1), (1, 0), (2, 0), (3, 0)], 80),
            vec![snake("other", &[(9, 9), (9, 8), (9, 7)], 80)],
            &[(0, 1), (0, 0)],
        );
        // Без роста выход из (0,0) в (1,0) открылся бы на третьем шаге.
        // После еды в (0,1) к этому моменту клетка ещё занята.
        assert_eq!(count(&gs, 0, 3, 4), 1);
    }

    #[test]
    fn do_not_reward_unneeded_meals_when_well_ahead() {
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[(3, 3), (3, 2), (3, 1), (3, 0), (4, 0), (5, 0), (6, 0)],
                80,
            ),
            vec![snake("other", &[(9, 9), (9, 8), (9, 7)], 80)],
            &[(4, 3), (5, 3), (6, 3)],
        );
        let cfg = settings();
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert!(bonuses(&ctx).is_none());
    }

    #[test]
    fn skip_urgent_food_groups_and_expired_comparisons() {
        let mut gs = state(
            11,
            11,
            snake("me", &[(3, 3), (3, 2), (3, 1)], 2),
            vec![snake("other", &[(9, 9), (9, 8), (9, 7)], 90)],
            &[(4, 3), (5, 3)],
        );
        let cfg = settings();
        let team = Team::default();
        assert!(bonuses(&Context::build(&gs, Instant::now(), &team, None, &cfg)).is_none());
        gs.you.health = 90;
        gs.board.snakes[0].health = 90;
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        ctx.deadline = Instant::now();
        assert!(bonuses(&ctx).is_none());
        gs.board
            .snakes
            .push(snake("third", &[(1, 10), (0, 10), (0, 9)], 90));
        assert!(bonuses(&Context::build(&gs, Instant::now(), &team, None, &cfg)).is_none());
    }

    #[test]
    fn compete_for_food_when_shorter_than_zmeika() {
        // 5277435a, ход 108. Соперник забирает еду в нижней части поля.
        #[rustfmt::skip]
        let gs = state(11,11,snake("me",&[
            (9,3),(10,3),(10,4),(10,5),(10,6),(10,7),(10,8),(10,9),(9,9),
            (9,10),(8,10),(7,10),(6,10),(5,10)
        ],92),vec![snake("Zmeika",&[
            (3,7),(2,7),(1,7),(1,8),(0,8),(0,9),(0,10),(1,10),(2,10),
            (3,10),(4,10),(4,9),(4,8),(5,8),(6,8),(7,8),(7,7)
        ],97)],&[(9,1),(10,0),(7,2),(0,0),(6,0)]);
        let team = Team::default();
        let cfg = settings();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        let scores = bonuses(&ctx).unwrap();
        assert!(scores[Down as usize] > scores[Up as usize]);
    }

    #[test]
    fn copper_loop_can_erase_a_four_cell_lead() {
        // 559fed12, ход 217. Еда справа от нас, у соперника цепочка у стены.
        #[rustfmt::skip]
        let mut gs = state(11,11,snake("me",&[
            (1,6),(0,6),(0,5),(1,5),(1,4),(2,4),(2,3),(2,2),(3,2),(4,2),(4,1),
            (5,1),(5,2),(6,2),(6,1),(7,1),(7,0),(8,0),(9,0),(9,1),(9,2),(9,3)
        ],98),vec![snake("CopperLoop",&[
            (7,8),(6,8),(6,7),(6,6),(5,6),(5,5),(5,4),(4,4),(4,5),(4,6),(3,6),
            (3,7),(3,8),(3,9),(2,9),(1,9),(1,8),(2,8)
        ],99)],&[(10,4),(0,0),(10,10),(10,7),(1,0),(10,6),(6,0),(9,7),(8,6),(2,6),(10,3)]);
        gs.board.snakes.swap(0, 1);
        let team = Team::default();
        assert_eq!(count(&gs, 0, 9, 4), 4);
        let mut cfg = settings();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        let scores = bonuses(&ctx).unwrap();
        assert!(scores[Right as usize] > scores[Up as usize]);
        cfg.control.duel_chain_capture = 0.0;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        assert!(bonuses(&ctx).is_none());
    }
}
