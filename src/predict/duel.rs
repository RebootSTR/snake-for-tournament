//! Три модели следующего хода в дуэли. Все признаки считаем с точки зрения
//! той змейки, чей ход предсказываем, только по текущему полю.
use crate::context::{Contest, Context, MoveInfo};
use crate::grid::UNREACHABLE;

pub const DIM: usize = 19;
pub type Features = [f64; DIM];

/// Порядок соответствует весам в [predict]. Дистанции и доступность клеток
/// уже посчитаны в Context. Новых поисков пути для модели нет.
pub fn features(ctx: &Context, m: &MoveInfo) -> Option<Features> {
    if !ctx.is_duel() || !m.legal {
        return None;
    }
    let me = ctx.me;
    let other = ctx.opponents[0];
    let length = me.length.max(1) as f64;
    let board = &ctx.state.board;
    let p = m.target;
    let nearer = |d: u16, rival: u16| {
        d != UNREACHABLE && (d + 1 < rival || (d + 1 == rival && me.length > other.length))
    };
    let area = m
        .dist
        .iter()
        .zip(&ctx.opp_dist[0])
        .filter(|&(&d, &r)| nearer(d, r))
        .count() as f64;
    let mut food = None;
    let mut own_food = 0;
    for &f in &board.food {
        let d = m.distance_to(&ctx.grid, f);
        if d != UNREACHABLE {
            food = Some(food.map_or(d, |best: u16| best.min(d)));
            own_food += usize::from(nearer(d, ctx.opp_distance(0, f)));
        }
    }
    let straight = me
        .body
        .get(1)
        .is_some_and(|neck| neck.step(m.dir) == me.head);
    let exits = p
        .neighbors()
        .into_iter()
        .filter(|&q| q != me.head && ctx.grid.passable_at(q, 2))
        .count();
    let edge =
        p.x.min(p.y)
            .min(board.width - 1 - p.x)
            .min(board.height - 1 - p.y);
    let center = (2 * p.x - board.width + 1).abs() + (2 * p.y - board.height + 1).abs();
    let dist = p.manhattan(other.head) as f64;
    let hunger = 1.0 - me.health as f64 / 100.0;
    let to_food = food.map_or(0.0, |d| 1.0 / (1.0 + f64::from(d)));
    let flag = |x: bool| if x { 1.0 } else { 0.0 };
    Some([
        flag(m.contest != Contest::None),
        flag(m.space < me.length),
        (m.space as f64 / length).min(1.0),
        area / ctx.grid.cells() as f64,
        (area / length).min(1.0),
        flag(m.eats),
        flag(m.eats) * hunger,
        to_food,
        to_food * hunger,
        own_food as f64,
        center as f64 / 2.0,
        flag(edge == 0),
        flag(straight),
        dist,
        1.0 / (1.0 + dist),
        p.manhattan(*me.body.last()?) as f64,
        exits as f64,
        flag(exits == 0),
        flag(
            other
                .body
                .get(1)
                .is_some_and(|neck| neck.step(m.dir) == other.head),
        ),
    ])
}

/// Вероятности только по легальным направлениям. Если нет выхода,
/// обычная модель выберет запасной ход.
pub(super) fn probabilities(ctx: &Context) -> Option<super::Probs> {
    let cfg = &ctx.settings.predict;
    if cfg.duel_model_depth == 0 || !ctx.is_duel() {
        return None;
    }
    let weights = match ctx.me.length.cmp(&ctx.opponents[0].length) {
        std::cmp::Ordering::Less => &cfg.duel_shorter,
        std::cmp::Ordering::Equal => &cfg.duel_equal,
        std::cmp::Ordering::Greater => &cfg.duel_longer,
    };
    let scores = ctx.moves.each_ref().map(|m| {
        features(ctx, m).map_or(f64::NEG_INFINITY, |x| {
            x.iter().zip(weights).map(|(f, w)| f * w).sum::<f64>()
        })
    });
    let best = scores[super::argmax(&scores)];
    if !best.is_finite() {
        return None;
    }
    let exp = scores.map(|x| (x - best).exp());
    let sum = exp.iter().sum::<f64>();
    Some(exp.map(|v| v / sum))
}

#[cfg(test)]
mod tests {
    use crate::geometry::Direction::*;
    use crate::predict::{Predictor, library};
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};

    #[test]
    fn forecast_and_rollout_use_the_opponents_length_and_perspective() {
        let mut cfg = Settings::default();
        cfg.predict.duel_model_depth = 1;
        cfg.predict.duel_shorter[5] = 12.0; // еда
        cfg.predict.duel_equal[12] = 12.0; // прямо
        cfg.predict.duel_longer[18] = 12.0; // параллельно нам
        let team = Team::default();
        let models = library();
        let body = [(3, 3), (2, 3), (1, 3), (0, 3), (0, 2)];
        for (len, want) in [(3, Down), (4, Right), (5, Up)] {
            let gs = state(
                7,
                7,
                snake("us", &[(5, 5), (5, 4), (5, 3), (5, 2)], 90),
                vec![snake("other", &body[..len], 90)],
                &[(3, 2)],
            );
            let mut predictor = Predictor::default();
            predictor.observe(&gs, &models, Some("us"), &team, &cfg);
            let f = predictor.forecast("other", &cfg.predict).unwrap();
            assert!(f.duel_model);
            assert!(f.probs[want as usize] > 0.99);
            assert_eq!(f.probs[Left as usize], 0.0);
            assert!((f.probs.iter().sum::<f64>() - 1.0).abs() < 1e-10);
            let op = gs.board.snakes.iter().find(|s| s.id == "other").unwrap();
            assert_eq!(predictor.duel_move(&gs, op, &cfg, 1), Some(want));
            assert_eq!(predictor.duel_move(&gs, op, &cfg, 2), None);
        }
    }

    #[test]
    fn no_model_in_a_group_and_no_stale_forecast_after_a_turn() {
        let mut cfg: Settings = toml::from_str(include_str!("../../settings.toml")).unwrap();
        let mut gs = state(
            7,
            7,
            snake("us", &[(6, 6), (6, 5), (6, 4)], 90),
            vec![
                snake("op", &[(0, 0), (1, 0), (2, 0)], 90),
                snake("third", &[(4, 4), (4, 3), (4, 2)], 90),
            ],
            &[],
        );
        let mut predictor = Predictor::default();
        let models = library();
        let team = Team::default();
        cfg.predict.duel_model_depth = 2;
        predictor.observe(&gs, &models, Some("us"), &team, &cfg);
        let op = gs.board.snakes.iter().find(|s| s.id == "op").unwrap();
        assert_eq!(predictor.duel_move(&gs, op, &cfg, 1), None);
        assert!(!predictor.forecast("op", &cfg.predict).unwrap().duel_model);
        gs.board.snakes.retain(|s| s.id != "third");
        gs.turn += 1;
        predictor.observe(&gs, &models, Some("us"), &team, &cfg);
        let op = gs.board.snakes.iter().find(|s| s.id == "op").unwrap();
        assert_eq!(predictor.duel_move(&gs, op, &cfg, 1), Some(Up));
        let next = snake("op", &[(0, 6), (0, 5), (0, 4)], 80);
        let mut sim = gs.clone();
        *sim.board.snakes.iter_mut().find(|s| s.id == "op").unwrap() = next.clone();
        sim.turn += 1;
        assert_eq!(predictor.duel_move(&sim, &next, &cfg, 2), Some(Right));
        assert_eq!(predictor.duel_move(&gs, op, &cfg, 1), Some(Up));
        cfg.predict.duel_model_depth = 0;
        assert_eq!(predictor.duel_move(&gs, op, &cfg, 1), None);
    }
}
