//! Когда нужна: всегда, но с самым низким приоритетом. Это страховка на случай,
//! если остальные стратегии не нужны или не нашли хода.

use crate::context::Context;

/// Приоритет — `survive.priority` в `settings.toml`. Настройки проверяют, что он ниже всех остальных.
pub fn check(ctx: &Context) -> Option<u32> {
    Some(ctx.settings.survive.priority)
}
