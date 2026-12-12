//! Выбор стратегии и хода.
//!
//! 1. Каждая стратегия проверяет обстановку (`check`) и сообщает приоритет или отказ.
//! 2. Стратегии сортируются по приоритету.
//! 3. Ход берётся у первой стратегии, которая его предложила.
//!    Ход в стену или тело отклоняется, если есть хоть один не смертельный ход.
//! 4. Если никто не помог, выбирается легальный ход с наибольшим простором.

use std::cmp::Reverse;

use crate::context::Context;
use crate::geometry::Direction;
use crate::strategy::Strategy;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Decision {
    pub dir: Direction,
    /// Имя стратегии, которая выбрала ход, или `"fallback"`.
    pub strategy: &'static str,
    pub priority: u32,
}

pub fn decide(ctx: &Context, strategies: &[Box<dyn Strategy>]) -> Decision {
    let mut ranked: Vec<(u32, &dyn Strategy)> = strategies
        .iter()
        .filter_map(|s| s.check(ctx).map(|p| (p, s.as_ref())))
        .collect();
    // Сортировка устойчивая: при равном приоритете сохраняется порядок регистрации.
    ranked.sort_by_key(|&(p, _)| Reverse(p));

    let any_legal = ctx.legal_moves().next().is_some();
    for (priority, strategy) in ranked {
        let Some(dir) = strategy.play(ctx) else {
            continue;
        };
        if any_legal && !ctx.move_info(dir).legal {
            tracing::warn!(
                strategy = strategy.name(),
                dir = dir.as_str(),
                "стратегия предложила смертельный ход, пропускаю"
            );
            continue;
        }
        return Decision {
            dir,
            strategy: strategy.name(),
            priority,
        };
    }

    Decision {
        dir: fallback(ctx),
        strategy: "fallback",
        priority: 0,
    }
}

fn fallback(ctx: &Context) -> Direction {
    ctx.legal_moves()
        .max_by_key(|m| m.space)
        .map_or(Direction::Up, |m| m.dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};
    use std::time::Instant;

    /// Стратегия-провокатор: всегда хочет идти вниз.
    struct AlwaysDown(u32);

    impl Strategy for AlwaysDown {
        fn name(&self) -> &'static str {
            "always-down"
        }
        fn check(&self, _ctx: &Context) -> Option<u32> {
            Some(self.0)
        }
        fn play(&self, _ctx: &Context) -> Option<Direction> {
            Some(Direction::Down)
        }
    }

    /// Стратегия, которая никогда не нужна.
    struct Never;

    impl Strategy for Never {
        fn name(&self) -> &'static str {
            "never"
        }
        fn check(&self, _ctx: &Context) -> Option<u32> {
            None
        }
        fn play(&self, _ctx: &Context) -> Option<Direction> {
            panic!("play не должен вызываться, если check вернул None")
        }
    }

    #[test]
    fn highest_priority_wins_and_deadly_moves_are_rejected() {
        let gs = state(
            7,
            7,
            snake("me", &[(3, 3), (3, 2), (3, 1)], 90),
            vec![],
            &[],
        );
        let ctx = Context::new(&gs, Instant::now());

        // Вниз — наше тело: ход отклонён, побеждает fallback.
        let d = decide(&ctx, &[Box::new(AlwaysDown(99)), Box::new(Never)]);
        assert_eq!(d.strategy, "fallback");
        assert!(ctx.move_info(d.dir).legal);

        // А с настоящими стратегиями выбирает survive.
        let d = decide(&ctx, &crate::strategy::registry());
        assert_eq!(d.strategy, "survive");
        assert!(ctx.move_info(d.dir).legal);
    }

    #[test]
    fn legal_move_from_corner_with_all_strategies() {
        // Пример из документации: голова в углу (0,0), справа своё тело. Единственный ход — вверх.
        let gs = state(
            11,
            11,
            snake("me", &[(0, 0), (1, 0), (2, 0)], 54),
            vec![snake("op", &[(5, 4), (5, 3), (6, 3), (6, 2)], 16)],
            &[(5, 5), (9, 0), (2, 6)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(
            decide(&ctx, &crate::strategy::registry()).dir,
            Direction::Up
        );
    }
}
