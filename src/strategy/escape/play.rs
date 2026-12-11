//! Максимизируем территорию при худшем ответе ближайшего врага.

use std::cmp::Reverse;

use crate::context::{Context, Danger};
use crate::geometry::Direction;
use crate::grid::territory;
use crate::tactics;

pub fn play(ctx: &Context) -> Option<Direction> {
    super::check::check(ctx)?;
    let nearest = ctx
        .opponents
        .iter()
        .copied()
        .min_by_key(|o| o.head.manhattan(ctx.me.head));
    ctx.legal_moves()
        .filter(|m| m.danger() < Danger::HeadDraw)
        .take_while(|_| !ctx.time_left().is_zero())
        .filter_map(|m| {
            let worst = ctx
                .tactics
                .replies(ctx.me, m.dir, nearest)
                .map(|board| {
                    tactics::area(&board, &territory(&board), &ctx.me.id).map(|(count, _)| count)
                })
                .min()?;
            Some((Reverse(worst), m.danger(), Reverse(m.space), m.dir))
        })
        .min_by_key(|&(worst, danger, space, _)| (worst, danger, space))
        .map(|(_, _, _, dir)| dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn takes_the_exit_with_more_territory_against_the_worst_reply() {
        // Игра 82444064. Если враг идёт на встречу головами, ход вниз отдаёт нам всё поле,
        // но при уходе врага вправо нам остаётся 8 клеток. Ход вправо оставляет минимум 35.
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (6, 10),
                    (5, 10),
                    (4, 10),
                    (3, 10),
                    (3, 9),
                    (3, 8),
                    (3, 7),
                    (3, 6),
                    (3, 5),
                    (3, 4),
                    (2, 4),
                ],
                90,
            ),
            vec![snake(
                "op",
                &[(6, 8), (6, 7), (5, 7), (5, 8), (5, 9), (4, 9), (4, 8)],
                90,
            )],
            &[(10, 4), (8, 4)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(ctx.tactics.territory(ctx.me), 9);
        assert_eq!(play(&ctx), Some(Direction::Right));
    }
}
