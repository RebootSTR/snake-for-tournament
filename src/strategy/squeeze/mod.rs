use crate::context::Context;
use crate::geometry::Direction;

use super::Strategy;

mod check;
mod play;

pub struct Squeeze;

impl Strategy for Squeeze {
    fn name(&self) -> &'static str {
        "squeeze"
    }

    fn check(&self, ctx: &Context) -> Option<u32> {
        check::check(ctx)
    }

    fn play(&self, ctx: &Context) -> Option<Direction> {
        play::choice(ctx).map(|(dir, _)| dir)
    }
}
