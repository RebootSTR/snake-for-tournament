use crate::context::Context;
use crate::geometry::Direction;

use super::Strategy;

mod check;
mod play;

pub struct Escape;

impl Strategy for Escape {
    fn name(&self) -> &'static str {
        "escape"
    }

    fn check(&self, ctx: &Context) -> Option<u32> {
        check::check(ctx)
    }

    fn play(&self, ctx: &Context) -> Option<Direction> {
        play::play(ctx)
    }
}
