//! Выбираем близкого врага с наименьшей территорией относительно его длины.

use crate::api::Battlesnake;
use crate::context::Context;

pub fn check(ctx: &Context) -> Option<u32> {
    let (_, mate) = super::play::choice(ctx)?;
    let settings = &ctx.settings.squeeze;
    Some(if mate {
        settings.priority_mate
    } else if ctx.is_duel() {
        settings.priority_duel
    } else {
        settings.priority_group
    })
}

pub fn target<'a>(ctx: &Context<'a>) -> Option<&'a Battlesnake> {
    let settings = &ctx.settings.squeeze;
    ctx.opponents
        .iter()
        .copied()
        .filter(|o| o.head.manhattan(ctx.me.head) <= settings.max_distance)
        .map(|o| (o, ctx.tactics.territory(o) as f64 / o.length.max(1) as f64))
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
        .map(|(o, _)| o)
        .filter(|_| {
            ctx.tactics.territory(ctx.me) as f64
                >= settings.min_territory_ratio * ctx.me.length as f64
        })
}
