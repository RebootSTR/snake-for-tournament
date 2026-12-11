//! Ход: наименее опасный, а среди равных — с наибольшим простором и ближе к центру.
//!
//! Порядок важности:
//! 1. не умереть сразу (стена или тело);
//! 2. не подставиться под более длинного соперника;
//! 3. не остаться без безопасного выхода на втором ходу;
//! 4. не заехать в карман меньше своей длины;
//! 5. остальные риски (ничья голова в голову, столкновение с головой напарника);
//! 6. больше простора;
//! 7. ближе к центру.

use std::cmp::Reverse;

use crate::api::Coord;
use crate::context::{Context, Danger};
use crate::geometry::Direction;

pub fn play(ctx: &Context) -> Option<Direction> {
    let center = Coord::new(ctx.grid.width() / 2, ctx.grid.height() / 2);
    ctx.moves
        .iter()
        .min_by_key(|m| {
            let danger = m.danger();
            (
                danger == Danger::Death,
                danger == Danger::HeadLoss,
                danger < Danger::HeadLoss && ctx.two_turn_risk(m),
                m.space < ctx.me.length,
                danger,
                Reverse(m.space),
                m.target.manhattan(center),
            )
        })
        .map(|m| m.dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn avoids_longer_head_and_own_body() {
        // Справа от клетки (3,2) голова более длинного соперника, снизу наше тело.
        let gs = state(
            7,
            7,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![snake("op", &[(4, 2), (5, 2), (6, 2), (6, 3)], 90)],
            &[],
        );
        let ctx = Context::new(&gs, Instant::now());
        let dir = play(&ctx).unwrap();
        assert!(
            matches!(dir, Direction::Up | Direction::Left),
            "выбран {dir:?}"
        );
    }

    #[test]
    fn prefers_open_space_over_pocket() {
        // Вправо — карман из двух клеток (3,0)-(4,0): сверху шея соперника, которая уйдёт нескоро.
        // Наша длина 4, в карман мы не поместимся. Вверх — открытое поле.
        let gs = state(
            5,
            5,
            snake("me", &[(2, 0), (1, 0), (0, 0), (0, 1)], 90),
            vec![snake(
                "op",
                &[(4, 2), (4, 1), (3, 1), (3, 2), (3, 3), (4, 3), (4, 4)],
                90,
            )],
            &[],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(ctx.move_info(Direction::Right).space, 2);
        assert_eq!(play(&ctx), Some(Direction::Up));
    }

    #[test]
    fn returns_some_move_even_when_all_moves_are_deadly() {
        // Змейка 1x1 на поле 1x1: ходить некуда, но ответить нужно.
        let gs = state(1, 1, snake("me", &[(0, 0)], 90), vec![], &[]);
        let ctx = Context::new(&gs, Instant::now());
        assert!(play(&ctx).is_some());
    }
}
