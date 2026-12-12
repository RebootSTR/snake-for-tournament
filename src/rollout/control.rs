//! Цена первого хода при худшем ответе. Длинная змейка удерживает прижим,
//! короткая старается закрыть доступ к еде, не рискуя встречей голов.

use crate::api::Board;
use crate::context::{Context, MoveInfo};
use crate::grid::{self, Grid};
use crate::tactics;

use super::{Outcome, group};

#[derive(Clone, Copy)]
enum Goal {
    Press,
    Supply,
}

fn goal(ctx: &Context) -> Option<(Goal, f64)> {
    let weights = &ctx.settings.control;
    let active = match ctx.opponents.as_slice() {
        [op] if ctx.me.length > op.length && ctx.me.health >= ctx.settings.squeeze.duel_health => {
            (Goal::Press, weights.duel_press)
        }
        [op] if ctx.me.length < op.length => (Goal::Supply, weights.duel_recover),
        [_, _] => (Goal::Supply, weights.trio_setup),
        _ => return None,
    };
    if active.1 == 0.0 || !ctx.allies.is_empty() || ctx.time_left().is_zero() {
        return None;
    }
    let hungry = ctx.nearest_food_distance().is_some_and(|d| {
        ctx.me.health <= i32::from(d).saturating_add(ctx.settings.eat.health_margin)
    });
    let reserve = match active.0 {
        Goal::Press => ctx.settings.squeeze.min_territory_ratio,
        Goal::Supply => 1.0,
    };
    (!hungry && ctx.tactics.territory(ctx.me) as f64 >= ctx.me.length as f64 * reserve)
        .then_some(active)
}

/// Учитываем только предложенные живые линии. Если проверка прервана,
/// не сравниваем частично рассчитанные оценки с полными.
pub(super) fn bonuses(ctx: &Context, outcomes: &[Outcome]) -> Option<[f64; 4]> {
    let (goal, weight) = goal(ctx)?;
    let mut alive = outcomes.iter().filter(|o| o.died_at.is_none());
    let first = alive.next()?.first;
    if !alive.any(|o| o.first != first) {
        return None;
    }
    let mut result = [0.0; 4];
    for m in ctx.good_moves() {
        if outcomes
            .iter()
            .any(|o| o.first == m.dir && o.died_at.is_none())
        {
            result[m.dir as usize] = weight * worst_reply(ctx, goal, m)?;
        }
    }
    let different = outcomes
        .iter()
        .any(|o| o.died_at.is_none() && result[o.first as usize] != result[first as usize]);
    (different && !ctx.time_left().is_zero()).then_some(result)
}

/// Фиксируем наш ход. В 1 на 2 учитываем все сочетания ответов, включая
/// одновременное перекрытие двух выходов.
fn worst_reply(ctx: &Context, goal: Goal, m: &MoveInfo) -> Option<f64> {
    let board = &ctx.state.board;
    if !matches!(board.snakes.len(), 2 | 3) {
        return None;
    }
    let me = board.snakes.iter().position(|s| s.id == ctx.me.id)?;
    let grid = Grid::build(board, |_| 0);
    let mut worst = 1.0_f64;
    for next in group::replies(board, &grid, me, m.dir) {
        if ctx.time_left().is_zero() {
            return None;
        }
        worst = worst.min(value(ctx, goal, m.eats, &next));
        if worst == 0.0 {
            break;
        }
    }
    Some(worst)
}

fn value(ctx: &Context, goal: Goal, ate: bool, board: &Board) -> f64 {
    let Some(me) = board.snakes.iter().position(|s| s.id == ctx.me.id) else {
        return 0.0;
    };
    if board.snakes.len() == 1 {
        return 1.0;
    }
    let grid = Grid::build(board, |_| 0);
    let claims = grid::claims(board, &grid);
    let us = &board.snakes[me];
    if claims.count[me] < us.length || !tactics::has_exit(board, &us.id) {
        return 0.0;
    }
    if matches!(goal, Goal::Press) {
        let other = &board.snakes[1 - me];
        let ratio = ctx.settings.squeeze.min_territory_ratio;
        if us.length <= other.length || (claims.count[me] as f64) < us.length as f64 * ratio {
            return 0.0;
        }
        let reserve = other.length as f64 * ratio;
        return (1.0 - claims.count[1 - me] as f64 / reserve).max(0.0);
    }

    // Считаем клетки, в которые можно прийти первым, даже если голова у края.
    // На поле 11×11 центр — квадрат от (4,4) до (6,6) включительно.
    let mut center = 0;
    let mut owned = 0;
    for (i, owner) in claims.owner.iter().enumerate() {
        let c = grid.coord(i);
        if (2 * c.x + 1 - board.width).abs() <= 2 && (2 * c.y + 1 - board.height).abs() <= 2 {
            center += 1;
            owned += usize::from(*owner == Some(me));
        }
    }
    let center_share = owned as f64 / center.max(1) as f64;
    let total = ctx.state.board.food.len();
    if total == 0 {
        return center_share;
    }
    let available = board
        .food
        .iter()
        .filter_map(|&f| grid.index(f))
        .filter(|&i| claims.owner[i] == Some(me) && i32::from(claims.time[i]) <= us.health)
        .count();
    let food_share = (available + usize::from(ate)) as f64 / total as f64;
    (center_share + food_share) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::GameState;
    use crate::geometry::Direction::*;
    use crate::predict::{self, Predictor};
    use crate::rollout::{self, Inputs};
    use crate::settings::Settings;
    use crate::strategy;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[rustfmt::skip]
    fn smartsnake() -> GameState {
        // 76c2dc24, кадр 311. Вниз идём на клетку уходящего хвоста.
        state(11, 11, snake("me", &[
            (5,4),(5,5),(5,6),(5,7),(4,7),(4,8),(3,8),(3,7),
            (3,6),(3,5),(2,5),(2,4),(2,3),(2,2),(2,1),(2,0),
            (3,0),(4,0),(4,1),(3,1),(3,2),(4,2),(5,2),(5,3),
        ],86), vec![snake("smartsnake", &[
            (6,1),(5,1),(5,0),(6,0),(7,0),(8,0),(8,1),(9,1),(9,2),
            (8,2),(8,3),(9,3),(10,3),(10,4),(9,4),(9,5),(9,6),(9,7)
        ],68)], &[(0,9),(4,4),(7,1)])
    }

    #[test]
    fn down_keeps_both_replies_pinned_while_left_opens_the_board() {
        let gs = smartsnake();
        let team = Team::default();
        let mut settings = Settings::default();
        assert!(goal(&Context::new(&gs, Instant::now())).is_none());
        settings.control.duel_press = 8.0;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        let grid = Grid::build(&gs.board, |_| 0);
        let remaining = |dir| {
            group::replies(&gs.board, &grid, 0, dir)
                .map(|b| grid::territory(&b)[1])
                .collect::<Vec<_>>()
        };
        assert_eq!(remaining(Down), [2, 1]);
        assert_eq!(remaining(Left), [78, 48]);
        assert!(worst_reply(&ctx, Goal::Press, ctx.move_info(Down)).unwrap() > 0.9);
        assert_eq!(
            worst_reply(&ctx, Goal::Press, ctx.move_info(Left)),
            Some(0.0)
        );
        let inputs = Inputs {
            strategies: &strategy::registry(),
            models: &predict::library(),
            predictor: &Predictor::default(),
            team: &team,
        };
        assert_eq!(rollout::decide_move(&ctx, &inputs).dir, Down);
    }

    #[test]
    fn no_pressure_when_hungry_out_of_time_or_short_on_space() {
        let mut gs = smartsnake();
        let team = Team::default();
        let mut settings = Settings::default();
        settings.control.duel_press = 8.0;
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert!(matches!(goal(&ctx), Some((Goal::Press, _))));
        ctx.deadline = Instant::now();
        assert!(goal(&ctx).is_none());
        gs.you.health = 2;
        gs.board.snakes[0].health = 2;
        settings.squeeze.duel_health = 1;
        assert!(goal(&Context::build(&gs, Instant::now(), &team, None, &settings)).is_none());
        settings.squeeze.min_territory_ratio = 10.0;
        let gs = smartsnake();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert!(goal(&ctx).is_none());
        assert_eq!(
            worst_reply(&ctx, Goal::Press, ctx.move_info(Down)),
            Some(0.0)
        );
    }

    #[test]
    fn supply_respects_length_stage_and_team() {
        let mut gs = state(
            11,
            11,
            snake("me", &[(2, 5), (1, 5), (0, 5)], 80),
            vec![snake("rival", &[(8, 5), (9, 5), (10, 5), (10, 4)], 90)],
            &[(4, 5)],
        );
        let mut settings = Settings::default();
        settings.control.duel_recover = 4.0;
        settings.control.trio_setup = 3.0;
        let team = Team::default();
        let check = |gs: &GameState, team: &Team| {
            goal(&Context::build(gs, Instant::now(), team, None, &settings)).map(|(_, w)| w)
        };
        assert_eq!(check(&gs, &team), Some(4.0));
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        let forward = worst_reply(&ctx, Goal::Supply, ctx.move_info(Right)).unwrap();
        let away = worst_reply(&ctx, Goal::Supply, ctx.move_info(Down)).unwrap();
        assert!(forward > away);
        gs.board.snakes[1].length = 3;
        gs.board.snakes[1].body.pop();
        assert_eq!(check(&gs, &team), None);
        gs.board
            .snakes
            .push(snake("ally", &[(9, 9), (9, 10), (10, 10)], 90));
        assert_eq!(check(&gs, &team), Some(3.0));
        assert_eq!(check(&gs, &Team::new(["ally"])), None);
        gs.board
            .snakes
            .push(snake("other", &[(1, 9), (0, 9), (0, 10)], 90));
        assert_eq!(check(&gs, &team), None);
    }
}
