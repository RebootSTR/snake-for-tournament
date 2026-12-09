//! Выживание: запасная стратегия, применима всегда.
//! Выбирает наименее опасный ход с наибольшим простором.

mod check;
mod play;

use super::Strategy;
use crate::context::Context;
use crate::geometry::Direction;

pub struct Survive;

impl Strategy for Survive {
    fn name(&self) -> &'static str {
        "survive"
    }

    fn check(&self, ctx: &Context) -> Option<u32> {
        check::check(ctx)
    }

    fn play(&self, ctx: &Context) -> Option<Direction> {
        play::play(ctx)
    }
}
