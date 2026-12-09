//! Ход: сокращаем расстояние до клеток, куда может сходить голова жертвы.
//! Если мы встанем в такую клетку одновременно с ней, она погибнет, а мы нет.

use std::cmp::Reverse;

use crate::api::Coord;
use crate::context::Context;
use crate::geometry::Direction;
use crate::grid::UNREACHABLE;

use super::check::prey;

pub fn play(ctx: &Context) -> Option<Direction> {
    let prey = prey(ctx)?;
    let goals: Vec<Coord> = prey
        .head
        .neighbors()
        .into_iter()
        .filter(|&c| ctx.grid.passable_at(c, 1))
        .collect();
    ctx.good_moves()
        .filter_map(|m| {
            let d = goals
                .iter()
                .map(|&g| m.distance_to(&ctx.grid, g))
                .min()
                .filter(|&d| d != UNREACHABLE)?;
            Some((d, Reverse(m.space), m.dir))
        })
        .min_by_key(|&(d, space, _)| (d, space))
        .map(|(_, _, dir)| dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Contest;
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
}
