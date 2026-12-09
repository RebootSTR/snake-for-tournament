//! Еда: идти к ближайшей еде, до которой мы доберёмся раньше соперников.
//! Срочно — когда заканчивается здоровье; обычно — чтобы быть длиннее соперника.

mod check;
mod play;

use super::Strategy;
use crate::context::Context;
use crate::geometry::Direction;

pub struct Eat;

impl Strategy for Eat {
    fn name(&self) -> &'static str {
        "eat"
    }

    fn check(&self, ctx: &Context) -> Option<u32> {
        check::check(ctx)
    }

    fn play(&self, ctx: &Context) -> Option<Direction> {
        play::play(ctx)
    }
}
