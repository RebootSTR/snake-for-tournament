//! Ход: первый шаг к ближайшей «нашей» еде среди безопасных ходов с достаточным простором.
//!
//! Еда «наша», если мы дойдём до неё раньше всех соперников (или одновременно, но будучи длиннее).
//! Когда голодаем, годится любая достижимая еда. Если включён прогноз по еде, соперник,
//! который почти наверняка уходит от еды (`eat.rival_heading_min`), считается на 2 хода дальше:
//! шаг прочь и шаг назад.

use std::cmp::Reverse;

use crate::api::Coord;
use crate::context::Context;
use crate::geometry::Direction;
use crate::grid::UNREACHABLE;

use super::check::is_starving;

pub fn play(ctx: &Context) -> Option<Direction> {
    let starving = is_starving(ctx);
    let targets: Vec<Coord> = ctx
        .state
        .board
        .food
        .iter()
        .copied()
        .filter(|&f| starving || is_ours(ctx, f))
        .collect();
    if targets.is_empty() {
        return None;
    }
    ctx.good_moves()
        .filter_map(|m| {
            let d = targets
                .iter()
                .map(|&f| m.distance_to(&ctx.grid, f))
                .min()
                .filter(|&d| d != UNREACHABLE)?;
            Some((d, Reverse(m.space), m.dir))
        })
        .min_by_key(|&(d, space, _)| (d, space))
        .map(|(_, _, dir)| dir)
}

/// Дойдём ли мы до еды раньше соперников.
fn is_ours(ctx: &Context, food: Coord) -> bool {
    let mine = ctx.my_distance(food);
    if mine == UNREACHABLE {
        return false;
    }
    ctx.opponents.iter().enumerate().all(|(i, opp)| {
        let mut theirs = ctx.opp_distance(i, food);
        if theirs != UNREACHABLE
            && ctx
                .heading_toward(opp, food)
                .is_some_and(|p| p < ctx.settings.eat.rival_heading_min)
        {
            theirs = theirs.saturating_add(2);
        }
        theirs > mine || (theirs == mine && opp.length < ctx.me.length)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn goes_to_food_we_reach_first() {
        // Еда (1,4) ближе к нам, еда (7,4) — к сопернику.
        let gs = state(
            9,
            9,
            snake("me", &[(1, 2), (1, 1), (1, 0)], 90),
            vec![snake("op", &[(7, 6), (7, 7), (7, 8), (8, 8)], 90)],
            &[(1, 4), (7, 4)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(play(&ctx), Some(Direction::Up));
    }

    #[test]
    fn skips_food_the_opponent_reaches_first() {
        // Единственная еда ближе к сопернику: не тратим ход.
        let gs = state(
            9,
            9,
            snake("me", &[(1, 2), (1, 1), (1, 0)], 90),
            vec![snake("op", &[(7, 6), (7, 7), (7, 8), (8, 8)], 90)],
            &[(7, 4)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(play(&ctx), None);
    }

    #[test]
    fn food_is_ours_when_the_closer_rival_is_leaving() {
        // Еда (4,4): сопернику до неё 2 хода вниз, нам 3. Но прогноз уверен, что он уходит влево.
        let gs = state(
            9,
            9,
            snake("me", &[(1, 4), (0, 4), (0, 3)], 90),
            vec![snake("op", &[(4, 6), (4, 7), (4, 8), (5, 8)], 90)],
            &[(4, 4)],
        );
        // Порядок Direction::ALL: Up, Down, Left, Right.
        let leaving: crate::predict::Forecasts =
            [("op".to_string(), [0.01, 0.01, 0.97, 0.01])].into();
        let team = crate::team::Team::default();
        let mut on = Settings::default();
        on.forecast.food = true;
        let mut off = Settings::default();
        off.forecast.food = false;
        let with = |s| Context::build(&gs, Instant::now(), &team, Some(&leaving), s);
        assert_eq!(play(&with(&off)), None, "без прогноза уступаем");
        assert_eq!(play(&with(&on)), Some(Direction::Right));
    }
}
