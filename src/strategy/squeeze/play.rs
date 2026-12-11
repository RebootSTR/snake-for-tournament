//! Урезаем территорию врага даже при его лучшем ответе, сохраняя свой запас.

use std::cmp::Reverse;

use crate::context::Context;
use crate::geometry::Direction;
use crate::grid::territory;
use crate::tactics;

pub fn choice(ctx: &Context) -> Option<(Direction, bool)> {
    *ctx.squeeze_move.get_or_init(|| choose(ctx))
}

fn choose(ctx: &Context) -> Option<(Direction, bool)> {
    if ctx.time_left().is_zero() {
        return None;
    }
    let target = super::check::target(ctx)?;
    let ratio = ctx.settings.squeeze.min_territory_ratio;
    ctx.good_moves()
        .take_while(|_| !ctx.time_left().is_zero())
        .filter_map(|m| {
            let (best_enemy, worst_ours, mate) =
                ctx.tactics.replies(ctx.me, m.dir, Some(target)).try_fold(
                    (0, usize::MAX, true),
                    |(enemy_max, ours_min, mate), board| {
                        let areas = territory(&board);
                        let (our_area, our_len) = tactics::area(&board, &areas, &ctx.me.id)?;
                        if (our_area as f64) < ratio * our_len as f64 {
                            return None;
                        }
                        let enemy_area =
                            tactics::area(&board, &areas, &target.id).map_or(0, |(count, _)| count);
                        let mate = mate
                            && !tactics::has_exit(&board, &target.id)
                            && tactics::has_exit(&board, &ctx.me.id);
                        Some((enemy_max.max(enemy_area), ours_min.min(our_area), mate))
                    },
                )?;
            Some((mate, best_enemy, worst_ours, m.dir))
        })
        .min_by_key(|&(mate, best_enemy, worst_ours, _)| {
            (Reverse(mate), best_enemy, Reverse(worst_ours))
        })
        .map(|(mate, _, _, dir)| (dir, mate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    #[test]
    fn pins_a_cornered_snake_from_the_center() {
        // Из угла соперник может только вправо. Наш ход вниз в (2,1) закрывает
        // его следующие выходы: (1,1) и (2,0) рядом с нашей более длинной головой.
        let gs = state(
            7,
            7,
            snake("me", &[(2, 2), (3, 2), (4, 2), (4, 3)], 90),
            vec![snake("op", &[(0, 0), (0, 1), (0, 2)], 90)],
            &[],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(choice(&ctx), Some((Direction::Down, true)));
        assert_eq!(
            super::super::check::check(&ctx),
            Some(ctx.settings.squeeze.priority_mate)
        );
    }

    #[test]
    fn pins_an_enemy_against_another_snakes_body() {
        // 93e7fd5d, ход 187 глазами Olej1. Hill держит угол из (3,4) и (4,3).
        // Ход в (5,5) закрывает жертве правый выход и позволяет закрыть нижний следом.
        #[rustfmt::skip]
        let gs = state(
            11, 11,
            snake("me", &[
                (5, 6), (5, 7), (6, 7), (6, 8), (6, 9), (6, 10), (7, 10), (8, 10),
                (8, 9), (9, 9), (9, 8), (9, 7), (9, 6), (9, 5), (8, 5),
            ], 84),
            vec![
                snake("hill", &[
                    (1, 2), (2, 2), (2, 3), (2, 4), (2, 5), (2, 6), (3, 6), (3, 5),
                    (3, 4), (3, 3), (4, 3), (5, 3), (6, 3), (7, 3), (8, 3),
                ], 94),
                snake("prey", &[
                    (4, 5), (4, 6), (4, 7), (3, 7), (3, 8), (2, 8), (2, 7), (1, 7),
                    (1, 8), (1, 9),
                ], 90),
            ],
            &[(10, 4), (1, 1)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(choice(&ctx), Some((Direction::Down, true)));
    }

    #[test]
    fn never_targets_a_teammate_while_there_is_an_enemy() {
        let me = snake("me", &[(2, 2), (3, 2), (4, 2), (4, 3)], 90);
        let teammate = snake("mate", &[(0, 0), (0, 1), (0, 2)], 90);
        let distant = snake("enemy", &[(10, 10), (10, 9), (10, 8)], 90);
        let team = Team::new(["mate"]);
        let gs = state(11, 11, me.clone(), vec![teammate.clone(), distant], &[]);
        let ctx = Context::with_team(&gs, Instant::now(), &team);
        assert_eq!(choice(&ctx), None);

        let gs = state(11, 11, me, vec![teammate], &[]);
        let ctx = Context::with_team(&gs, Instant::now(), &team);
        assert_eq!(choice(&ctx), Some((Direction::Down, true)));
    }
}
