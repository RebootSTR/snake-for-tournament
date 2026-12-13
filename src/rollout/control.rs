//! Цена первого хода при худшем ответе. Длинная змейка удерживает прижим,
//! короткая старается закрыть доступ к еде, не рискуя встречей голов.

use crate::api::{Board, Coord};
use crate::context::{Context, MoveInfo};
use crate::geometry::Direction;
use crate::grid::{self, Grid};
use crate::tactics;

use super::{Outcome, group};

#[derive(Clone, Copy)]
enum Goal {
    Press,
    Pin,
    Intercept,
    Contain,
    BlockTurn,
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
    (active.1 > 0.0 && ready(ctx, active.0)).then_some(active)
}

fn ready(ctx: &Context, goal: Goal) -> bool {
    if !ctx.allies.is_empty() || ctx.time_left().is_zero() {
        return false;
    }
    let hungry = ctx.nearest_food_distance().is_some_and(|d| {
        ctx.me.health <= i32::from(d).saturating_add(ctx.settings.eat.health_margin)
    });
    let reserve = match goal {
        Goal::Press | Goal::Pin | Goal::Intercept | Goal::Contain | Goal::BlockTurn => {
            ctx.settings.squeeze.min_territory_ratio
        }
        Goal::Supply => 1.0,
    };
    !hungry && ctx.tactics.territory(ctx.me) as f64 >= ctx.me.length as f64 * reserve
}

pub(super) fn pinned(ctx: &Context) -> bool {
    matches!(ctx.opponents.as_slice(), [op] if ctx.is_duel()
        && (ctx.tactics.territory(op) as f64) < op.length as f64 * ctx.settings.control.duel_pin_ratio)
}

/// В тесноте даже короткая змейка может удерживать выход своим телом.
/// Учитываем и направления, которые не предложила ни одна стратегия.
pub(super) fn pin(ctx: &Context) -> Option<[f64; 4]> {
    let weight = ctx.settings.control.duel_pin_weight;
    if weight == 0.0 || !pinned(ctx) || !ready(ctx, Goal::Pin) {
        return None;
    }
    let mut scores = [0.0; 4];
    let mut low = 1.0_f64;
    let mut high = 0.0_f64;
    for m in ctx.good_moves() {
        let held = worst_reply(ctx, Goal::Pin, m)?;
        low = low.min(held);
        high = high.max(held);
        scores[m.dir as usize] = held;
    }
    (high > low && !ctx.time_left().is_zero())
        .then(|| scores.map(|value| (value - low).max(0.0) * weight))
}

/// Обычный перехват предполагает движение прямо. Для прижима телом
/// рассматриваем также поворот вдоль стены, если выход к центру закрыт.
pub(super) fn intercept(ctx: &Context) -> Option<[f64; 4]> {
    let c = &ctx.settings.control;
    let [op] = ctx.opponents.as_slice() else {
        return None;
    };
    let (goal, approach, parallel) = match ctx.me.length.cmp(&op.length) {
        std::cmp::Ordering::Greater => (
            Goal::Intercept,
            c.duel_intercept_weight,
            c.duel_parallel_weight,
        ),
        std::cmp::Ordering::Less => (Goal::Contain, c.duel_contain_weight, 0.0),
        std::cmp::Ordering::Equal => (Goal::Contain, 0.0, 0.0),
    };
    if approach + parallel + c.duel_wall_cut_weight == 0.0
        || ctx.me.health <= ctx.settings.eat.health_margin
        || ctx.me.head.manhattan(op.head) > c.duel_intercept_range
        || !ready(ctx, goal)
    {
        return None;
    }

    // У сложенной на старте змейки нет известного направления.
    let neck = op.body.get(1)?;
    let forward = Direction::ALL
        .into_iter()
        .find(|&d| neck.step(d) == op.head)?;
    let mut scores = [0.0_f64; 4];
    let board = &ctx.state.board;
    for along in ctx.tactics.legal_moves(op) {
        let straight = along == forward && approach + parallel > 0.0;
        if !straight && c.duel_wall_cut_weight == 0.0 {
            continue;
        }
        let vertical = matches!(along, Direction::Up | Direction::Down);
        let cross = |p: Coord| if vertical { p.x } else { p.y };
        let end = if vertical { board.width } else { board.height } - 1;
        let low = cross(op.head) <= end - cross(op.head);
        let inset = |p: Coord| if low { cross(p) } else { end - cross(p) };
        if inset(op.head) >= c.duel_intercept_rows {
            continue;
        }
        let inward = match (vertical, low) {
            (true, true) => Direction::Right,
            (true, false) => Direction::Left,
            (false, true) => Direction::Up,
            (false, false) => Direction::Down,
        };
        let target = op.head.step(along);
        // AlphaPVP, 93b0fc69. Продвигаемся на клетку впереди следующей
        // головы, на соседнем ряду со стороны центра. При параллельном
        // движении расстояние до головы не сокращается.
        let cut = (c.duel_wall_cut_weight > 0.0 && !ctx.grid.passable_at(op.head.step(inward), 1))
            .then(|| target.step(along).step(inward));
        for m in ctx.good_moves() {
            if inset(m.target) <= inset(op.head) {
                continue;
            }
            let mut score = 0.0;
            if straight && m.target.manhattan(target) < ctx.me.head.manhattan(target) {
                let weight = approach + if m.dir == forward { parallel } else { 0.0 };
                if weight > 0.0 {
                    score = weight * worst_reply(ctx, goal, m)?;
                }
            }
            if cut == Some(m.target) {
                // Проверяем своё выживание и запас места при всех ответах,
                // включая уход противника в противоположную сторону.
                let cut_goal = if along == forward {
                    Goal::Contain
                } else {
                    Goal::BlockTurn
                };
                score += c.duel_wall_cut_weight * worst_reply(ctx, cut_goal, m)?;
            }
            // Несколько возможных поворотов не увеличивают вес одного хода.
            let slot = &mut scores[m.dir as usize];
            *slot = slot.max(score);
        }
    }
    (!ctx.time_left().is_zero() && scores.iter().any(|&v| v > 0.0)).then_some(scores)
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
    if matches!(
        goal,
        Goal::Press | Goal::Pin | Goal::Intercept | Goal::Contain | Goal::BlockTurn
    ) {
        let other = &board.snakes[1 - me];
        let ratio = ctx.settings.squeeze.min_territory_ratio;
        if (claims.count[me] as f64) < us.length as f64 * ratio
            || (matches!(goal, Goal::Press | Goal::Intercept) && us.length <= other.length)
        {
            return 0.0;
        }
        // Если соперник только подходит к стене, мы ещё не знаем, куда
        // он повернёт. Не открываем ему поле, если он выберет другую сторону.
        if matches!(goal, Goal::BlockTurn) && claims.count[1 - me] > ctx.tactics.territory(other) {
            return 0.0;
        }
        // Перехват начинается до того, как у жертвы кончился простор.
        if !matches!(goal, Goal::Press | Goal::Pin) {
            return 1.0;
        }
        let reserve = other.length as f64
            * if matches!(goal, Goal::Pin) {
                ctx.settings.control.duel_pin_ratio
            } else {
                ratio
            };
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

    fn attack() -> Settings {
        toml::from_str(include_str!("../../scripts/duel-intercept.toml")).unwrap()
    }

    fn intercept_scores(gs: &GameState, settings: &Settings) -> Option<[f64; 4]> {
        let team = Team::default();
        let ctx = Context::build(gs, Instant::now(), &team, None, settings);
        intercept(&ctx)
    }

    #[rustfmt::skip]
    fn alpha_at_the_wall() -> GameState {
        // 93b0fc69, ход 259 глазами AlphaPVP. Голова на (6,3), противник идёт влево.
        let mut gs = state(11, 11, snake("us", &[
            (6,3),(7,3),(7,4),(7,5),(7,6),(7,7),(7,8),(8,8),
            (8,7),(8,6),(8,5),(8,4),(8,3),(8,2),(7,2),(7,1),
        ],87), vec![snake("op", &[
            (8,1),(9,1),(10,1),(10,2),(9,2),(9,3),(10,3),(10,4),(10,5),(10,6),
            (10,7),(10,8),(10,9),(10,10),(9,10),(8,10),(7,10),(6,10),(5,10),
            (4,10),(3,10),(3,9),(2,9),(2,8),(2,7),(1,7),
        ],97)], &[(10,0),(8,0),(1,8),(9,0),(7,9),(5,4),(4,5),(9,5)]);
        gs.turn = 259;
        gs.game.timeout = 5000;
        gs
    }

    #[test]
    fn short_snake_gets_in_front_then_holds_the_lane_until_the_corner() {
        let mut gs = alpha_at_the_wall();
        let mut cfg: Settings = toml::from_str(include_str!("../../settings.toml")).unwrap();
        let profile: Settings =
            toml::from_str(include_str!("../../scripts/duel-wall-cut.toml")).unwrap();
        cfg.control = profile.control;
        cfg.predict.duel_model_depth = 0; // В этом повторе используем только модель all.
        cfg.control.duel_hold_budget_ms = 500;
        cfg.safety.duel_depth = profile.safety.duel_depth;
        let team = Team::default();
        let models: Vec<_> = predict::library()
            .into_iter()
            .filter(|m| m.name == "all")
            .collect();
        let inputs = Inputs {
            strategies: &strategy::registry(),
            models: &models,
            predictor: &Predictor::default(),
            team: &team,
        };
        let decide = |game: &GameState, settings: &Settings| {
            let ctx = Context::build(game, Instant::now(), &team, None, settings);
            rollout::decide_move(&ctx, &inputs).dir
        };
        let mut before = cfg.clone();
        before.control.duel_wall_cut_weight = 0.0;
        assert_eq!(decide(&gs, &before), Up);
        for expected in [Down, Left, Left, Left, Left, Left, Left, Up] {
            let actual = decide(&gs, &cfg);
            assert_eq!(actual, expected, "turn {}", gs.turn);
            assert!(crate::sim::advance(&mut gs, &[actual, Left]).is_empty());
        }
        assert_eq!(gs.you.head, Coord::new(0, 3));
        assert_eq!(gs.board.snakes[1].head, Coord::new(0, 1));
    }

    #[test]
    fn wall_cut_requires_a_blocked_inward_turn_and_safe_food_margin() {
        let mut gs = alpha_at_the_wall();
        let mut cfg = Settings::default();
        assert!(intercept_scores(&gs, &cfg).is_none());
        cfg.control.duel_wall_cut_weight = 32.0;
        assert_eq!(intercept_scores(&gs, &cfg).unwrap()[Down as usize], 32.0);
        gs.you.health = 2;
        gs.board.snakes[0] = gs.you.clone();
        assert!(intercept_scores(&gs, &cfg).is_none());
        gs.you = snake("us", &[(6, 3), (7, 3), (7, 4)], 87);
        gs.board.snakes[0] = gs.you.clone();
        assert!(intercept_scores(&gs, &cfg).is_none());
    }

    #[test]
    fn anticipate_a_turn_only_if_the_other_turn_does_not_open_the_field() {
        let mut cfg = Settings::default();
        cfg.control.duel_wall_cut_weight = 32.0;
        // 22f515a1, ход 74. Andeo длиннее, подошёл к верхней стене.
        // Ход влево сохраняет прижим и при его повороте в другую сторону.
        #[rustfmt::skip]
        let andeo = state(11,11,snake("us",&[
            (8,8),(8,9),(9,9),(9,8),(9,7),(9,6),(9,5),(9,4),(9,3),(9,2),(8,2),
        ],87),vec![snake("op",&[
            (5,9),(5,8),(5,7),(5,6),(6,6),(6,5),(6,4),(6,3),(6,2),(6,1),(5,1),(4,1),
        ],87)],&[(10,0),(3,4),(0,6),(2,9),(3,9)]);
        assert_eq!(intercept_scores(&andeo, &cfg).unwrap()[Left as usize], 32.0);

        // cae82ef8, ход 51. При уходе вниз Zmeika может получить 69 клеток.
        #[rustfmt::skip]
        let zmeika = state(11,11,snake("us",&[
            (5,2),(5,3),(5,4),(5,5),(5,6),(5,7),
        ],88),vec![snake("op",&[
            (3,0),(3,1),(2,1),(2,2),(2,3),(2,4),(2,5),(2,6),(2,7),(2,7),
        ],100)],&[(1,10),(5,1),(5,9)]);
        assert!(intercept_scores(&zmeika, &cfg).is_none());
    }

    #[test]
    fn intercept_follows_the_inner_lane_even_if_no_strategy_offers_it() {
        // 963a416c, ход 197 со стороны Tensor Terror Zero. Прямо уходит
        // соперник на y=10. Вправо можно сохранить темп на y=7.
        #[rustfmt::skip]
        let gs = state(11, 11, snake("me", &[
            (6,7),(5,7),(4,7),(3,7),(2,7),(2,6),(3,6),(4,6),(4,5),
            (5,5),(6,5),(7,5),(8,5),(9,5),(10,5),(10,4),(9,4)
        ],64), vec![snake("op", &[
            (7,10),(6,10),(5,10),(4,10),(3,10),(3,9),(4,9),(4,8),
            (5,8),(5,9),(6,9),(7,9),(8,9),(9,9)
        ],84)], &[(0,0),(4,3),(6,8),(10,8)]);
        let mut cfg = attack();
        let scores = intercept_scores(&gs, &cfg).unwrap();
        assert_eq!(scores[Right as usize], 1.5);
        assert_eq!(scores[Up as usize], 1.0);
        assert_eq!(scores[Down as usize], 0.0);
        cfg.control.duel_intercept_weight = 0.0;
        assert_eq!(intercept_scores(&gs, &cfg).unwrap()[Up as usize], 0.0);
        let team = Team::default();
        let inputs = Inputs {
            strategies: &strategy::registry(),
            models: &predict::library(),
            predictor: &Predictor::default(),
            team: &team,
        };
        let choices = |settings: &Settings| {
            let mut ctx = Context::build(&gs, Instant::now(), &team, None, settings);
            ctx.deadline = Instant::now() + std::time::Duration::from_secs(5);
            rollout::decide(&ctx, &inputs).1
        };
        assert!(
            choices(&Settings::default())
                .iter()
                .all(|o| o.first != Right)
        );
        assert!(
            choices(&cfg)
                .iter()
                .any(|o| o.first == Right && o.strategy == "usual")
        );
    }

    #[test]
    fn intercept_requires_a_free_projection_and_a_length_advantage_after_every_reply() {
        // 82e2b63b, ход 46 на правом краю со стороны атакующего.
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (7, 3),
                    (7, 4),
                    (7, 5),
                    (7, 6),
                    (7, 7),
                    (6, 7),
                    (5, 7),
                    (4, 7),
                ],
                96,
            ),
            vec![snake(
                "op",
                &[(10, 2), (10, 1), (10, 0), (9, 0), (9, 1), (8, 1)],
                98,
            )],
            &[(2, 10), (3, 7)],
        );
        assert!(intercept_scores(&gs, &Settings::default()).is_none());
        let cfg = attack();
        let s = intercept_scores(&gs, &cfg).unwrap();
        assert_eq!(s[Right as usize], 1.0);
        assert_eq!(s[Down as usize], 0.0);
        let mut blocked = gs.clone();
        blocked.board.snakes[1] = snake("op", &[(10, 10), (10, 9), (10, 8)], 90);
        blocked.you = snake("me", &[(8, 9), (8, 8), (8, 7), (8, 6)], 90);
        blocked.board.snakes[0] = blocked.you.clone();
        assert!(intercept_scores(&blocked, &cfg).is_none());
        let mut closer = gs.clone();
        closer.you.body.pop();
        closer.you.length -= 1;
        closer.board.snakes[0] = closer.you.clone();
        assert!(intercept_scores(&closer, &cfg).is_some());
        // Еда сбоку от головы позволяет уравнять длины, если жертва
        // не пойдёт прямо. Нельзя оценивать только ожидаемый ответ.
        closer.board.food.push(Coord::new(9, 2));
        assert!(intercept_scores(&closer, &cfg).is_none());
    }

    #[test]
    fn shorter_snake_can_hold_the_inside_but_must_avoid_a_head_on_collision() {
        // e4f01107, ход 29. При отставании в две клетки оба варианта
        // сокращают дистанцию. Бонуса за прямой ход у короткой змейки нет.
        let mut gs = state(
            11,
            11,
            snake("me", &[(3, 4), (4, 4), (5, 4), (6, 4), (6, 3)], 79),
            vec![snake(
                "op",
                &[(2, 1), (3, 1), (4, 1), (5, 1), (6, 1), (6, 0), (5, 0)],
                89,
            )],
            &[(4, 5), (6, 6)],
        );
        assert!(intercept_scores(&gs, &attack()).is_none());
        let mut cfg: Settings =
            toml::from_str(include_str!("../../scripts/duel-contain.toml")).unwrap();
        cfg.control.duel_parallel_weight = 5.0;
        let s = intercept_scores(&gs, &cfg).unwrap();
        assert_eq!(s[Left as usize], 1.0);
        assert_eq!(s[Down as usize], 1.0);
        assert_eq!(s[Up as usize], 0.0);

        gs.you = snake("me", &[(2, 3), (3, 3), (4, 3), (5, 3), (6, 3)], 79);
        gs.board.snakes[0] = gs.you.clone();
        let s = intercept_scores(&gs, &cfg).unwrap();
        assert_eq!(s[Left as usize], 1.0);
        assert_eq!(s[Down as usize], 0.0);
        gs.board.snakes[1] = snake("op", &[(2, 1), (3, 1), (4, 1), (5, 1), (6, 1)], 89);
        assert!(intercept_scores(&gs, &cfg).is_none());
    }

    #[test]
    fn intercept_respects_edge_distance_room_health_and_stage() {
        let mut gs = state(
            11,
            11,
            snake("me", &[(5, 4), (4, 4), (3, 4), (2, 4)], 90),
            vec![snake("op", &[(6, 1), (5, 1), (4, 1)], 90)],
            &[(9, 9)],
        );
        let mut cfg = attack();
        assert!(intercept_scores(&gs, &cfg).is_some());
        cfg.control.duel_intercept_rows = 1;
        assert!(intercept_scores(&gs, &cfg).is_none());
        cfg.control.duel_intercept_rows = 2;
        cfg.control.duel_intercept_range = 3;
        assert!(intercept_scores(&gs, &cfg).is_none());
        cfg.control.duel_intercept_range = 4;
        cfg.squeeze.min_territory_ratio = 40.0;
        assert!(intercept_scores(&gs, &cfg).is_none());
        cfg = attack();
        gs.you.health = cfg.eat.health_margin + 1;
        gs.board.snakes[0].health = gs.you.health;
        assert!(intercept_scores(&gs, &cfg).is_none());
        gs.you.health = 90;
        gs.board.snakes[0].health = 90;
        let team = Team::default();
        let mut ctx = Context::build(&gs, Instant::now(), &team, None, &cfg);
        ctx.deadline = Instant::now();
        assert!(intercept(&ctx).is_none());
        gs.board
            .snakes
            .push(snake("third", &[(8, 8), (7, 8), (6, 8)], 90));
        assert!(intercept_scores(&gs, &cfg).is_none());
    }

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
