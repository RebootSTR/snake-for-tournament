//! Когда нужна (числа — в `settings.toml`, раздел `[eat]`):
//! - **срочно** (`priority_hungry`), если здоровья едва хватает, чтобы дойти до ближайшей еды;
//! - **обычно** (`priority_grow`), если мы не длиннее самого длинного соперника хотя бы на `length_lead`.

use crate::context::Context;

pub fn check(ctx: &Context) -> Option<u32> {
    let eat = &ctx.settings.eat;
    if is_starving(ctx) {
        return Some(eat.priority_hungry);
    }
    let want_to_grow =
        !ctx.opponents.is_empty() && ctx.me.length < ctx.longest_opponent() + eat.length_lead;
    want_to_grow.then_some(eat.priority_grow)
}

/// Здоровья едва хватает, чтобы дойти до ближайшей еды (с запасом `eat.health_margin`).
pub fn is_starving(ctx: &Context) -> bool {
    ctx.nearest_food_distance()
        .is_some_and(|d| ctx.me.health <= i32::from(d) + ctx.settings.eat.health_margin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::priority;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn urgent_when_hungry_normal_when_short_none_when_ahead() {
        let me = |health| snake("me", &[(1, 1), (1, 0), (0, 0)], health);
        let short_op = snake("op", &[(5, 5), (5, 6)], 90);
        let long_op = snake("op", &[(5, 5), (5, 6), (5, 7), (5, 8)], 90);
        let food = [(3, 1)];

        let gs = state(9, 9, me(5), vec![short_op.clone()], &food);
        assert_eq!(
            check(&Context::new(&gs, Instant::now())),
            Some(priority::URGENT)
        );

        let gs = state(9, 9, me(90), vec![long_op], &food);
        assert_eq!(
            check(&Context::new(&gs, Instant::now())),
            Some(priority::NORMAL)
        );

        // Мы длиннее на 1, хотим запас 2 — всё ещё хотим расти.
        let gs = state(9, 9, me(90), vec![short_op], &food);
        assert_eq!(
            check(&Context::new(&gs, Instant::now())),
            Some(priority::NORMAL)
        );

        let tiny_op = snake("op", &[(5, 5)], 90);
        let gs = state(9, 9, me(90), vec![tiny_op], &food);
        assert_eq!(check(&Context::new(&gs, Instant::now())), None);
    }
}
