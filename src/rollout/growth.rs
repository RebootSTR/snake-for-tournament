//! В дуэли можно снизить ценность только избыточной части роста.
//! Физические размеры, освобождение хвоста и исходы столкновений не меняются.

use crate::api::GameState;
use crate::context::Context;

/// Длина для оценки перевеса и потолка территории, здоровье для оценки еды.
pub(super) fn effective(
    ctx: &Context,
    gs: &GameState,
    me: usize,
    territory: f64,
    length: usize,
    health: i32,
) -> (f64, f64) {
    let full = (length as f64, f64::from(health));
    let eat = &ctx.settings.eat;
    let squeeze = &ctx.settings.squeeze;
    if (eat.duel_lead_limit == 0 && eat.duel_size_limit == 0)
        || !ctx.is_duel()
        || gs.board.snakes.len() != 2
        || length <= ctx.me.length
        || ctx.me.health < squeeze.duel_health
        || ctx
            .nearest_food_distance()
            .is_some_and(|d| ctx.me.health <= i32::from(d).saturating_add(eat.health_margin))
    {
        return full;
    }

    // Если соперник тоже вырос, еда для сохранения перевеса по-прежнему важна.
    let target = eat.length_lead.max(1);
    let other = gs.board.snakes[1 - me].length;
    let lead = ctx.me.length.saturating_sub(other);
    let unfed = i64::from(ctx.me.health) - i64::from(gs.turn.saturating_sub(ctx.state.turn));
    if lead < target || unfed <= 0 {
        return full;
    }

    let mut discount = 0.0_f64;
    if eat.duel_lead_limit > target {
        discount = (lead - target) as f64 / (eat.duel_lead_limit - target) as f64;
    }
    if eat.duel_size_limit > 0 {
        let size = (ctx.me.length as f64 / eat.duel_size_limit as f64).min(1.0);
        let reserve = gs.board.snakes[me].length as f64 * squeeze.min_territory_ratio;
        let crowding = (reserve / territory.max(1.0)).min(1.0);
        discount = discount.max(size * size * crowding);
    }
    let fraction = 1.0 - discount.min(1.0);
    let base_length = ctx.me.length as f64;
    let base_health = (unfed as f64).min(full.1);
    (
        base_length + fraction * (full.0 - base_length),
        base_health + fraction * (full.1 - base_health),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    fn growth(cfg: &Settings, lead: usize, hp: i32, area: f64, enemy_ate: bool) -> (f64, f64) {
        let gs = state(
            11,
            11,
            snake("me", &[(2, 5); 12], hp),
            vec![snake("op", &vec![(8, 5); 12 - lead], 80)],
            &[(3, 5)],
        );
        let ctx = Context::build(&gs, Instant::now(), &Team::default(), None, cfg);
        let mut next = gs.clone();
        next.turn += 1;
        next.board.snakes[0].length += 1;
        next.board.snakes[1].length += usize::from(enemy_ate);
        effective(&ctx, &next, 0, area, 13, 100)
    }

    #[test]
    fn lead_discount_is_gradual_and_keeps_necessary_meals() {
        let mut cfg = Settings::default();
        assert_eq!(growth(&cfg, 6, 81, 50.0, false), (13.0, 100.0));
        cfg.eat.duel_lead_limit = 6;
        assert_eq!(growth(&cfg, 2, 81, 50.0, false), (13.0, 100.0));
        assert_eq!(growth(&cfg, 4, 81, 50.0, false), (12.5, 90.0));
        assert_eq!(growth(&cfg, 6, 81, 50.0, false), (12.0, 80.0));
        assert_eq!(growth(&cfg, 8, 81, 50.0, false), (12.0, 80.0));
        assert_eq!(growth(&cfg, 3, 81, 50.0, true), (13.0, 100.0));
        assert_eq!(growth(&cfg, 6, 30, 50.0, false), (13.0, 100.0));
        cfg.squeeze.duel_health = 1;
        assert_eq!(growth(&cfg, 6, 5, 50.0, false), (13.0, 100.0));
    }

    #[test]
    fn size_discount_is_stronger_when_space_is_scarce() {
        let mut cfg = Settings::default();
        cfg.eat.duel_size_limit = 12;
        assert_eq!(growth(&cfg, 2, 81, 10.0, false), (12.0, 80.0));
        assert_eq!(growth(&cfg, 2, 81, 39.0, false), (12.5, 90.0));
        assert_eq!(growth(&cfg, 2, 81, 10.0, true), (13.0, 100.0));
        assert_eq!(growth(&cfg, 1, 81, 10.0, false), (13.0, 100.0));
        cfg.eat.duel_size_limit = 24;
        assert_eq!(growth(&cfg, 2, 81, 10.0, false), (12.75, 95.0));
    }
}
