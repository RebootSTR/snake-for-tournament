//! Когда нужна: есть соперник короче нас, мы можем добраться до его головы
//! и у нас достаточно здоровья (`hunt.min_health`), чтобы отвлечься от еды.

use crate::api::Battlesnake;
use crate::context::Context;
use crate::grid::UNREACHABLE;

pub fn check(ctx: &Context) -> Option<u32> {
    let hunt = &ctx.settings.hunt;
    (ctx.me.health >= hunt.min_health && prey(ctx).is_some()).then_some(hunt.priority)
}

/// Жертва: ближайший соперник короче нас, к голове которого есть путь.
pub fn prey<'a>(ctx: &Context<'a>) -> Option<&'a Battlesnake> {
    let ratio = ctx.settings.hunt.min_territory_ratio;
    ctx.opponents
        .iter()
        .copied()
        .filter(|o| o.length < ctx.me.length)
        .filter_map(|o| {
            let d = o
                .head
                .neighbors()
                .into_iter()
                .map(|n| ctx.my_distance(n))
                .min()
                .filter(|&d| d != UNREACHABLE)?;
            Some((d, o))
        })
        .min_by_key(|&(d, _)| d)
        .map(|(_, o)| o)
        .filter(|_| {
            ratio == 0.0 || ctx.tactics.territory(ctx.me) as f64 >= ratio * ctx.me.length as f64
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::priority;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn needs_shorter_opponent_and_health() {
        let me = |health| snake("me", &[(1, 1), (1, 0), (0, 0), (0, 1)], health);
        let short = snake("op", &[(5, 5), (5, 6)], 90);
        let long = snake("op", &[(5, 5), (5, 6), (5, 7), (5, 8), (6, 8)], 90);

        let gs = state(9, 9, me(90), vec![short.clone()], &[]);
        assert_eq!(
            check(&Context::new(&gs, Instant::now())),
            Some(priority::LOW)
        );

        let gs = state(9, 9, me(10), vec![short], &[]);
        assert_eq!(
            check(&Context::new(&gs, Instant::now())),
            None,
            "мало здоровья"
        );

        let gs = state(9, 9, me(90), vec![long], &[]);
        assert_eq!(
            check(&Context::new(&gs, Instant::now())),
            None,
            "соперник длиннее"
        );
    }

    #[test]
    fn never_hunts_teammate_while_enemies_remain() {
        let me = snake("me", &[(1, 1), (1, 0), (0, 0), (0, 1)], 90);
        let mate = snake("mate", &[(3, 1), (3, 2)], 90);
        let enemy = snake("enemy", &[(7, 7), (7, 8), (8, 8), (8, 7), (6, 7)], 90);
        let team = Team::new(["mate"]);

        let gs = state(9, 9, me.clone(), vec![mate.clone(), enemy], &[]);
        let ctx = Context::with_team(&gs, Instant::now(), &team);
        assert_eq!(check(&ctx), None, "короткий только напарник, враг длиннее");

        // Враги кончились — мир прекращается, напарник становится жертвой.
        let gs = state(9, 9, me, vec![mate], &[]);
        let ctx = Context::with_team(&gs, Instant::now(), &team);
        assert_eq!(prey(&ctx).map(|o| o.id.as_str()), Some("mate"));
        assert_eq!(check(&ctx), Some(priority::LOW));
    }
}
