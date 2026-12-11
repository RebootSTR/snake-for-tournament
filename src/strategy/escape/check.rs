//! Если доступной территории меньше собственной длины, нужно искать выход.

use crate::context::Context;

pub fn check(ctx: &Context) -> Option<u32> {
    (ctx.tactics.territory(ctx.me) < ctx.me.length).then_some(ctx.settings.escape.priority)
}
