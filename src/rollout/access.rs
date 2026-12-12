//! Доступ к открытому полю в дуэли и к еде при переходе из тройки в дуэль.
use super::group;
use crate::api::Board;
use crate::context::Context;
use crate::grid::{self, Grid};
use crate::settings::ControlSettings;
use crate::tactics;

/// Сравниваем только хорошие ходы. При нехватке времени отменяем всю поправку.
pub(super) fn bonuses(ctx: &Context) -> Option<[f64; 4]> {
    let c = &ctx.settings.control;
    let board = &ctx.state.board;
    let duel = match ctx.opponents.as_slice() {
        [op] if c.duel_exit_weight > 0.0 && op.length >= ctx.me.length => true,
        [_, _]
            if c.trio_supply_weight > 0.0
                && ctx.me.health <= c.trio_supply_health
                && !board.food.is_empty() =>
        {
            false
        }
        _ => return None,
    };
    if !ctx.allies.is_empty()
        || ctx.time_left().is_zero()
        || (duel
            && ctx.nearest_food_distance().is_some_and(|d| {
                ctx.me.health <= i32::from(d).saturating_add(ctx.settings.eat.health_margin)
            }))
    {
        return None;
    }
    let me = board.snakes.iter().position(|s| s.id == ctx.me.id)?;
    let grid = Grid::build(board, |_| 0);
    let mut scores = [0.0; 4];
    let mut transition = false;
    let mut low = f64::INFINITY;
    let mut high = 0.0_f64;
    for m in ctx.good_moves() {
        let mut worst = 1.0_f64;
        for next in group::replies(board, &grid, me, m.dir) {
            if ctx.time_left().is_zero() {
                return None;
            }
            let Some(i) = next.snakes.iter().position(|s| s.id == ctx.me.id) else {
                worst = 0.0;
                continue;
            };
            if next.snakes.len() == 1 {
                continue;
            }
            transition |= next.snakes.len() < board.snakes.len();
            let space = Grid::build(&next, |_| 0);
            let claims = grid::claims(&next, &space);
            let us = &next.snakes[i];
            let value = if claims.count[i] < us.length || !tactics::has_exit(&next, &us.id) {
                0.0
            } else if duel {
                exit(&next, i, &space, &claims, c)
            } else if m.eats {
                1.0
            } else {
                supply(&next, i, &space, &claims, c)
            };
            worst = worst.min(value);
        }
        low = low.min(worst);
        high = high.max(worst);
        scores[m.dir as usize] = worst
            * if duel {
                c.duel_exit_weight
            } else {
                c.trio_supply_weight
            };
    }
    (high > low && (duel || transition) && !ctx.time_left().is_zero()).then_some(scores)
}

// Ищем выход в уже свободный квадрат. Подход к нему может проходить через
// освобождающиеся хвосты, но не через клетки, которые раньше займёт соперник.
fn exit(board: &Board, me: usize, grid: &Grid, claims: &grid::Claims, c: &ControlSettings) -> f64 {
    let us = &board.snakes[me];
    let r = c.duel_exit_radius;
    let mut best = c.duel_exit_horizon;
    for (i, &time) in claims.time.iter().enumerate() {
        if claims.owner[i] != Some(me) || time >= best || i32::from(time) >= us.health {
            continue;
        }
        let center = grid.coord(i);
        if (-r..=r).all(|dx| {
            (-r..=r).all(|dy| {
                let p = crate::api::Coord::new(center.x + dx, center.y + dy);
                p == us.head || grid.passable_at(p, 0)
            })
        }) {
            best = time;
        }
    }
    1.0 - f64::from(best) / f64::from(c.duel_exit_horizon)
}

// Даже проигрываемая гонка оставляет шанс, если соперник свернёт.
// Учитываем время до голода и отставание от владельца клетки.
fn supply(
    board: &Board,
    me: usize,
    grid: &Grid,
    claims: &grid::Claims,
    c: &ControlSettings,
) -> f64 {
    let us = &board.snakes[me];
    let dist = grid.distances(us.head, 0);
    board
        .food
        .iter()
        .filter_map(|&f| grid.index(f))
        .map(|i| {
            let d = dist[i];
            if i32::from(d) > us.health {
                return 0.0;
            }
            let lag = if claims.owner[i] == Some(me) {
                0
            } else {
                d.saturating_sub(claims.time[i]).max(1)
            };
            let race = 1.0 - f64::from(lag.min(c.trio_supply_lag)) / f64::from(c.trio_supply_lag);
            race * (1.0 - f64::from(d) / f64::from(us.health + 1))
        })
        .fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::GameState;
    use crate::geometry::Direction::*;
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    // d8a536a1-dd3c-4e19-8994-00bc6bf90d40, ход 236.
    #[rustfmt::skip]
    fn corridor() -> GameState {
        state(11, 11, snake("FatTastySnakie", &[
            (8,2),(9,2),(10,2),(10,1),(10,0),(9,0),(8,0),(7,0),(6,0),
            (5,0),(4,0),(3,0),(3,1),(2,1),(2,2),(3,2),(4,2)
        ], 96), vec![snake("honey_badger", &[
            (3,5),(3,4),(2,4),(1,4),(0,4),(0,3),(0,2),(0,1),(0,0),
            (1,0),(1,1),(1,2),(1,3),(2,3),(3,3),(4,3),(5,3),(5,4),
            (6,4),(7,4),(7,3),(7,3)
        ], 100)], &[(3,9),(1,10),(7,2)])
    }

    // b88e61b4-1840-4d0d-9c6f-4f83aa5f828b, ход 243.
    #[rustfmt::skip]
    fn last_food() -> GameState {
        state(11, 11, snake("FatTastySnakie", &[
            (5,10),(5,9),(6,9),(7,9),(7,8),(6,8),(5,8),(4,8),(3,8),
            (3,7),(4,7),(5,7),(6,7),(6,6),(7,6),(7,5),(7,4),(7,3)
        ], 23), vec![snake("elizabeth4", &[
            (6,1),(6,2),(5,2),(4,2),(3,2),(3,3),(4,3),(5,3),(5,4),
            (4,4),(4,5),(3,5),(3,6),(2,6),(2,6)
        ], 100), snake("Knotwind", &[
            (3,10),(2,10),(1,10),(0,10),(0,9),(0,8),(1,8),(1,9),(2,9),
            (3,9),(4,9),(4,9)
        ], 100)], &[(10,5)])
    }

    fn evaluate(gs: &GameState, settings: &Settings) -> Option<[f64; 4]> {
        bonuses(&Context::build(
            gs,
            Instant::now(),
            &Team::default(),
            None,
            settings,
        ))
    }

    #[test]
    fn shorter_route_to_open_space_matters_only_outside_hunger() {
        let mut gs = corridor();
        let mut settings = Settings::default();
        assert_eq!(evaluate(&gs, &settings), None);
        settings.control.duel_exit_weight = 40.0;
        let scores = evaluate(&gs, &settings).unwrap();
        assert_eq!(scores[Up as usize], 30.0);
        assert_eq!(scores[Left as usize], 20.0);
        settings.control.duel_exit_horizon = 2;
        assert_eq!(evaluate(&gs, &settings), None);
        settings.control.duel_exit_horizon = 8;
        gs.board.snakes[0].health = 2;
        gs.you.health = 2;
        assert_eq!(evaluate(&gs, &settings), None);
    }

    #[test]
    fn detour_keeps_food_in_reach_after_a_possible_kill() {
        let mut gs = last_food();
        let mut settings = Settings::default();
        assert_eq!(evaluate(&gs, &settings), None);
        settings.control.trio_supply_weight = 32.0;
        let scores = evaluate(&gs, &settings).unwrap();
        assert!(scores[Right as usize] > 0.0);
        assert_eq!(scores[Left as usize], 0.0);
        let grid = Grid::build(&gs.board, |_| 0);
        assert!(group::replies(&gs.board, &grid, 0, Left).all(|b| b.snakes.len() == 2));
        settings.control.trio_supply_health = 22;
        assert_eq!(evaluate(&gs, &settings), None);
        settings.control.trio_supply_health = 23;
        gs.board.food.clear();
        assert_eq!(evaluate(&gs, &settings), None);
    }

    #[test]
    fn rollout_compares_the_unproposed_route_to_food() {
        use crate::{predict, rollout, strategy};
        let gs = last_food();
        let mut settings = Settings::default();
        settings.rollout.enabled = true;
        let team = Team::default();
        let strategies = strategy::select(None).unwrap();
        let models = predict::library();
        let predictor = predict::Predictor::default();
        let inputs = rollout::Inputs {
            strategies: &strategies,
            models: &models,
            predictor: &predictor,
            team: &team,
        };
        let play = |cfg: &Settings| {
            let ctx = Context::build(&gs, Instant::now(), &team, None, cfg);
            rollout::decide(&ctx, &inputs)
        };
        let (original, lines) = play(&settings);
        assert_eq!(original.dir, Left);
        assert!(lines.iter().all(|o| o.first == Left));
        settings.control.trio_supply_weight = 48.0;
        let (decision, lines) = play(&settings);
        assert!(
            lines
                .iter()
                .any(|o| o.first == Right && o.died_at.is_none())
        );
        assert_eq!(decision.dir, Right);
    }

    #[test]
    fn ordinary_trio_and_expired_budget_get_no_bonus() {
        let mut settings = Settings::default();
        settings.control.trio_supply_weight = 32.0;
        let gs = state(
            11,
            11,
            snake("me", &[(5, 5), (5, 4), (5, 3)], 20),
            vec![
                snake("a", &[(1, 1), (1, 0)], 80),
                snake("b", &[(9, 9), (9, 10)], 80),
            ],
            &[(5, 6)],
        );
        assert_eq!(evaluate(&gs, &settings), None);
        let gs = last_food();
        let team = Team::default();
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        ctx.deadline = Instant::now();
        assert_eq!(bonuses(&ctx), None);
    }
}
