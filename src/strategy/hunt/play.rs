//! Ход: сокращаем расстояние до клеток, куда может сходить голова жертвы.
//! Если мы встанем в такую клетку одновременно с ней, она погибнет, а мы нет.

use std::cmp::Reverse;

use crate::api::Coord;
use crate::context::Context;
use crate::geometry::Direction;
use crate::grid::{UNREACHABLE, territory};
use crate::tactics;

use super::check::prey;

pub fn play(ctx: &Context) -> Option<Direction> {
    let prey = prey(ctx)?;
    let goals: Vec<Coord> = prey
        .head
        .neighbors()
        .into_iter()
        .filter(|&c| ctx.grid.passable_at(c, 1))
        .collect();
    let mut candidates: Vec<_> = ctx
        .good_moves()
        .filter_map(|m| {
            let d = goals
                .iter()
                .map(|&g| m.distance_to(&ctx.grid, g))
                .min()
                .filter(|&d| d != UNREACHABLE)?;
            Some((d, Reverse(m.space), m.dir))
        })
        .collect();
    candidates.sort_by_key(|&(d, space, _)| (d, space));
    let ratio = ctx.settings.hunt.min_territory_ratio;
    candidates
        .into_iter()
        .find(|&(_, _, dir)| {
            ratio == 0.0
                || (!ctx.time_left().is_zero()
                    && ctx.tactics.replies(ctx.me, dir, Some(prey)).all(|board| {
                        tactics::area(&board, &territory(&board), &ctx.me.id)
                            .is_some_and(|(count, len)| count as f64 >= ratio * len as f64)
                    }))
        })
        .map(|(_, _, dir)| dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Contest;
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn steps_into_cell_the_shorter_head_may_enter() {
        // Голова жертвы (4,3) в двух клетках от нашей (4,1): клетка (4,2) — место встречи.
        let gs = state(
            9,
            9,
            snake("me", &[(4, 1), (4, 0), (3, 0), (2, 0)], 90),
            vec![snake("op", &[(4, 3), (4, 4)], 90)],
            &[],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(ctx.move_info(Direction::Up).contest, Contest::Weaker);
        assert_eq!(play(&ctx), Some(Direction::Up));
    }

    #[test]
    fn skips_the_chase_if_a_reply_leaves_no_territory() {
        // Игра 78fab1cb: охота тянет влево, к голове жертвы. При одном из её
        // ответов мы оказываемся у стены с 5 клетками на длину 9.
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (6, 0),
                    (6, 1),
                    (6, 2),
                    (5, 2),
                    (5, 3),
                    (5, 4),
                    (5, 5),
                    (5, 6),
                    (5, 7),
                ],
                90,
            ),
            vec![snake(
                "op",
                &[(3, 1), (3, 0), (4, 0), (4, 1), (4, 2), (4, 3)],
                90,
            )],
            &[(9, 0), (7, 6), (9, 2)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert!(ctx.good_moves().any(|m| m.dir == Direction::Left));
        assert_eq!(play(&ctx), Some(Direction::Right));

        let team = Team::default();
        let mut settings = Settings::default();
        settings.hunt.min_territory_ratio = 0.0;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert_eq!(play(&ctx), Some(Direction::Left));

        settings.hunt.min_territory_ratio = 10.0;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert!(super::super::check::check(&ctx).is_none());
        assert!(
            play(&ctx).is_none(),
            "розыгрыш тоже не должен начинать охоту"
        );
    }
}
