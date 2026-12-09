//! Охота: если мы длиннее соперника, идём навстречу его голове.
//! Столкновение голов с более короткой змейкой убивает её, а нас оставляет в живых.

mod check;
mod play;

use super::Strategy;
use crate::context::Context;
use crate::geometry::Direction;

pub struct Hunt;

impl Strategy for Hunt {
    fn name(&self) -> &'static str {
        "hunt"
    }

    fn check(&self, ctx: &Context) -> Option<u32> {
        check::check(ctx)
    }

    fn play(&self, ctx: &Context) -> Option<Direction> {
        play::play(ctx)
    }
}
