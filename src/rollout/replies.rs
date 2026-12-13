//! Дополнительные варианты в дуэли. Каждый ответ разыгрываем до обычной
//! глубины. При нехватке времени целиком отбрасываем незаконченный уровень.
use super::{
    Context, Direction, Inputs, Opponents, Outcome, Played, Reply, Strategy, grid, play_out, sim,
};
use std::time::{Duration, Instant};

pub(super) fn refine(
    ctx: &Context,
    inputs: &Inputs,
    opponents: &Opponents,
    outcomes: &mut [Outcome],
    order: &[(u32, usize, &dyn Strategy)],
) {
    let c = &ctx.settings.control;
    // Оставляем минимум половину оставшегося времени на выход и проверку выживания.
    let budget = Duration::from_millis(c.duel_reply_budget_ms.into()).min(ctx.time_left() / 2);
    let end = ctx.deadline.min(Instant::now() + budget);
    let depth = c.duel_reply_depth.min(ctx.rollout_settings().depth);
    for level in 1..=depth {
        let mut complete = Vec::with_capacity(outcomes.len());
        for (outcome, &(_, _, strategy)) in outcomes.iter().zip(order) {
            let mut worst: Option<Played> = None;
            let paths = paths(ctx, outcome.first, level);
            for path in paths {
                let Some(v) = play_out(
                    ctx,
                    strategy,
                    outcome.first,
                    inputs,
                    opponents,
                    Reply::Branch(path, end),
                ) else {
                    return;
                };
                if v.score < outcome.score && worst.as_ref().is_none_or(|w| v.score < w.score) {
                    worst = Some(v);
                }
            }
            complete.push(worst);
        }
        if Instant::now() >= end {
            return;
        }
        for (o, worst) in outcomes.iter_mut().zip(complete) {
            if let Some(v) = worst {
                o.score = v.score;
                o.died_at = v.died_at;
                o.trace = v.trace;
            }
        }
    }
}

/// Доступность второй клетки зависит от одновременного первого шага обеих
/// змеек, включая еду и освобождение хвостов. Терминальную ветку не теряем.
fn paths(ctx: &Context, first: Direction, depth: u32) -> Vec<[Option<Direction>; 2]> {
    let mut result = Vec::new();
    let op = ctx.opponents[0];
    let other = usize::from(ctx.state.board.snakes[0].id == ctx.me.id);
    for d in ctx.tactics.legal_moves(op) {
        let start = result.len();
        if depth == 2 {
            let mut board = ctx.state.board.clone();
            let mut moves = [first; 2];
            moves[other] = d;
            sim::step(&mut board, &moves);
            if board.snakes.len() == 2 {
                let head = board.snakes[other].head;
                let grid = grid::Grid::build(&board, |_| 0);
                for e in Direction::ALL {
                    if grid.passable_at(head.step(e), 1) {
                        result.push([Some(d), Some(e)])
                    }
                }
            }
        }
        if result.len() == start {
            result.push([Some(d), None]);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Direction::*;
    use crate::predict::{Predictor, library};
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};

    #[test]
    fn second_step_uses_the_moved_board_in_either_snake_order() {
        let mut gs = state(
            7,
            7,
            snake("us", &[(5, 4), (5, 3), (5, 2)], 70),
            vec![snake("op", &[(0, 0), (1, 0), (2, 0)], 80)],
            &[],
        );
        for _ in 0..2 {
            let ctx = Context::new(&gs, Instant::now());
            assert_eq!(paths(&ctx, Up, 1), [[Some(Up), None]]);
            assert_eq!(
                paths(&ctx, Up, 2),
                [[Some(Up), Some(Up)], [Some(Up), Some(Right)]]
            );
            gs.board.snakes.reverse();
        }
    }

    #[test]
    fn terminal_head_collision_is_kept_at_both_depths() {
        let gs = state(
            7,
            7,
            snake("us", &[(2, 0), (3, 0), (4, 0)], 80),
            vec![snake("op", &[(0, 0), (0, 1), (0, 2)], 80)],
            &[],
        );
        let ctx = Context::new(&gs, Instant::now());
        for depth in [1, 2] {
            assert_eq!(paths(&ctx, Left, depth), [[Some(Right), None]]);
        }
    }

    #[test]
    fn expired_budget_preserves_the_completed_plan() {
        let gs = state(
            7,
            7,
            snake("us", &[(3, 1), (3, 0)], 80),
            vec![snake("op", &[(3, 3), (3, 4), (3, 5)], 80)],
            &[],
        );
        let mut cfg = Settings::default();
        cfg.control.duel_reply_depth = 2;
        cfg.control.duel_reply_budget_ms = 100;
        let team = Team::default();
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        let inputs = Inputs {
            strategies: &crate::strategy::registry(),
            models: &library(),
            predictor: &Predictor::default(),
            team: &team,
        };
        let opponents = Opponents {
            models: inputs.models,
            chosen: &[],
            me: "us",
            team: &team,
            team_game: false,
            settings: &cfg,
        };
        let order: [(u32, usize, &dyn Strategy); 1] = [(0, 0, &super::super::Usual)];
        let mut plans = [Outcome {
            strategy: "usual",
            priority: 0,
            first: Up,
            died_at: None,
            score: 10.0,
            trace: vec![],
        }];
        ctx.deadline = Instant::now();
        refine(&ctx, &inputs, &opponents, &mut plans, &order);
        assert!(plans[0].trace.is_empty());
        assert_eq!(plans[0].score, 10.0);
        ctx.deadline = Instant::now() + Duration::from_secs(2);
        refine(&ctx, &inputs, &opponents, &mut plans, &order);
        assert_eq!(plans[0].died_at, Some(1));
        assert_eq!(plans[0].trace.len(), 1);
    }

    #[test]
    #[rustfmt::skip]
    fn lynx_340_checks_the_missing_exit() {
        let mut gs=state(11,11,snake("us",&[
            (4,2),(4,3),(5,3),(5,4),(5,5),(6,5),(6,4),(6,3),(7,3),(7,4),
            (7,5),(7,6),(7,7),(8,7),(8,6),(8,5),(8,4),(8,3),(8,2),(8,1),
            (7,1),(7,2),(6,2),(5,2),(5,1),(5,0),(4,0)],56),vec![snake("op",&[
            (10,10),(10,9),(10,8),(10,7),(10,6),(10,5),(10,4),(9,4),(9,5),(9,6),
            (9,7),(9,8),(9,9),(8,9),(7,9),(6,9),(5,9),(5,8),(6,8),(6,7),(6,6),
            (5,6),(5,7),(4,7),(4,6),(4,5),(4,4),(3,4),(3,3)],99)],&[(0,0)]);
        gs.turn=340;
        gs.game.timeout=5000;
        let mut cfg: Settings=toml::from_str(include_str!("../../settings.toml")).unwrap();
        let profile:Settings=toml::from_str(include_str!("../../scripts/duel-branches.toml")).unwrap();
        cfg.control=profile.control;
        cfg.safety=profile.safety;
        cfg.predict.duel_model_depth=10;
        cfg.control.duel_hold_budget_ms=100;
        cfg.control.duel_reply_budget_ms=100;
        let team=Team::default();
        let inputs=Inputs{strategies:&crate::strategy::registry(),models:&library(),
            predictor:&Predictor::default(),team:&team};
        let choose=|s: &Settings|super::super::decide(&Context::build(&gs,Instant::now(),&team,None,s),&inputs);
        cfg.control.duel_all_moves=false;
        let (old,plans)=choose(&cfg);
        assert!(plans.iter().all(|p|p.first==Down));
        assert_eq!(old.dir,Down);
        cfg.control.duel_all_moves=true;
        let (new,plans)=choose(&cfg);
        assert!(plans.iter().any(|o|o.first==Left));
        assert_eq!(new.dir,Left);
    }
}
