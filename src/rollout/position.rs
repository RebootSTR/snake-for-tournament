//! В дуэли сравниваем первые ходы против всех ответов. После каждого ответа
//! план можно менять. Это поправка к розыгрышу, а не замена проверки выживания.

use std::time::{Duration, Instant};

use super::{Outcome, group};
use crate::api::Board;
use crate::context::Context;
use crate::geometry::Direction;
use crate::grid::{self, Grid};
use crate::tactics;

fn hungry(ctx: &Context) -> bool {
    let distance = ctx.nearest_food_distance().unwrap_or(0);
    ctx.me.health <= i32::from(distance).saturating_add(ctx.settings.eat.health_margin)
}

pub(super) fn ahead(ctx: &Context) -> bool {
    ctx.is_duel() && ctx.me.length > ctx.longest_opponent() && !hungry(ctx)
}

pub(super) fn bonuses(ctx: &Context, outcomes: &[Outcome]) -> Option<[f64; 4]> {
    let c = &ctx.settings.control;
    if (c.duel_space_weight == 0.0 && c.duel_food_weight == 0.0)
        || !ctx.is_duel()
        || !ctx.allies.is_empty()
        || hungry(ctx)
        || ctx.time_left().is_zero()
    {
        return None;
    }
    let board = &ctx.state.board;
    // Удержать соперника в кармане может и более короткая змейка.
    let space = c.duel_space_weight;
    let food = if board.food.is_empty() {
        0.0
    } else {
        c.duel_food_weight
    };
    if space + food == 0.0 || ctx.tactics.territory(ctx.me) < ctx.me.length {
        return None;
    }
    let search = Search {
        me: board.snakes.iter().position(|s| s.id == ctx.me.id)?,
        space,
        food,
        horizon: c.duel_food_horizon,
        deadline: ctx
            .deadline
            .min(Instant::now() + Duration::from_millis(c.duel_hold_budget_ms.into())),
    };
    // У нескольких стратегий может быть один и тот же первый ход.
    let mut dirs = ctx
        .good_moves()
        .filter(|m| {
            outcomes
                .iter()
                .any(|o| o.first == m.dir && o.died_at.is_none())
        })
        .peekable();
    let first = dirs.next()?;
    dirs.peek()?;
    let grid = Grid::build(board, |_| 0);
    let mut scores = [0.0; 4];
    let mut low = space + food;
    let mut high = 0.0_f64;
    for m in std::iter::once(first).chain(dirs) {
        let value = search.after(board, &grid, m.dir, c.duel_hold_depth, 0.0, space + food)?;
        scores[m.dir as usize] = value;
        low = low.min(value);
        high = high.max(value);
    }
    // Не прибавляем общую часть, в том числе к сравнению с запасным выходом.
    (high > low && Instant::now() < search.deadline)
        .then(|| scores.map(|value| (value - low).max(0.0)))
}

struct Search {
    me: usize,
    space: f64,
    food: f64,
    horizon: u16,
    deadline: Instant,
}

impl Search {
    // Отсечение альфа-бета. На первом уровне считаем точное значение для
    // каждого направления, чтобы разницей можно было поправить баллы планов.
    fn after(
        &self,
        board: &Board,
        grid: &Grid,
        dir: Direction,
        depth: u32,
        alpha: f64,
        mut beta: f64,
    ) -> Option<f64> {
        for next in group::replies(board, grid, self.me, dir) {
            if Instant::now() >= self.deadline {
                return None;
            }
            if next.snakes.len() < 2 {
                if next
                    .snakes
                    .first()
                    .is_none_or(|s| s.id != board.snakes[self.me].id)
                {
                    return Some(0.0);
                }
                // Мы выиграли при этом ответе. Соперник может выбрать другой.
                continue;
            }
            let grid = Grid::build(&next, |_| 0);
            let value = if depth == 1 {
                self.position(&next, &grid)
            } else {
                let mut best = alpha;
                for d in Direction::ALL {
                    if !grid.passable_at(next.snakes[self.me].head.step(d), 1) {
                        continue;
                    }
                    best = best.max(self.after(&next, &grid, d, depth - 1, best, beta)?);
                    if best >= beta {
                        break;
                    }
                }
                best
            };
            beta = beta.min(value);
            if beta <= alpha {
                break;
            }
        }
        Some(beta)
    }

    fn position(&self, board: &Board, grid: &Grid) -> f64 {
        let claims = grid::claims(board, grid);
        let us = &board.snakes[self.me];
        if claims.count[self.me] < us.length || !tactics::has_exit(board, &us.id) {
            return 0.0;
        }
        // Клетки голов в claims.count не входят. Чем меньше свободен соперник,
        // тем выше оценка, даже если наш запас уже достиг потолка розыгрыша.
        let cells = grid.cells().saturating_sub(2).max(1);
        let other = 1 - self.me;
        let denied = 1.0 - claims.count[other] as f64 / cells as f64;
        let mut access = [0.0_f64; 2];
        if self.food > 0.0 {
            for &f in &board.food {
                let Some(i) = grid.index(f) else { continue };
                let Some(owner) = claims.owner[i] else {
                    continue;
                };
                let time = claims.time[i];
                if time <= self.horizon && i32::from(time) <= board.snakes[owner].health {
                    let value = f64::from(self.horizon - time + 1) / f64::from(self.horizon);
                    access[owner] = access[owner].max(value);
                }
            }
        }
        self.space * denied + self.food * (1.0 + access[self.me] - access[other]) / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::GameState;
    use crate::geometry::Direction::*;
    use crate::settings::Settings;
    use crate::team::Team;
    use crate::testkit::{snake, state};

    fn experiment() -> Settings {
        toml::from_str(include_str!("../../scripts/duel-position.toml")).unwrap()
    }

    fn search() -> Search {
        let c = experiment().control;
        Search {
            me: 0,
            space: c.duel_space_weight,
            food: c.duel_food_weight,
            horizon: c.duel_food_horizon,
            deadline: Instant::now() + Duration::from_secs(30),
        }
    }

    fn pair(dirs: [Direction; 2]) -> [Outcome; 2] {
        dirs.map(|first| Outcome {
            first,
            strategy: "test",
            priority: 1,
            died_at: None,
            score: 0.0,
            trace: vec![],
        })
    }

    fn compare(gs: &GameState, dirs: [Direction; 2], depth: u32) -> [f64; 4] {
        let mut cfg = experiment();
        cfg.control.duel_hold_depth = depth;
        cfg.control.duel_hold_budget_ms = 500;
        let ctx = Context::build(gs, Instant::now(), &Team::default(), None, &cfg);
        bonuses(&ctx, &pair(dirs)).expect("два разных безопасных плана")
    }

    #[rustfmt::skip]
    fn knotwind() -> GameState {
        // 80b9e9e2, ход 321. Уход вправо даёт еду и открывает сопернику центр.
        state(11,11,snake("us",&[
            (5,10),(5,9),(5,8),(5,7),(5,6),(5,5),(6,5),(7,5),(8,5),(8,4),(8,3),(8,2),
            (8,1),(8,0),(9,0),(9,1),(9,2),(9,3),(9,4),(9,5),(9,6),(9,7),(8,7)
        ],48),vec![snake("Knotwind",&[
            (1,8),(2,8),(3,8),(3,7),(3,6),(3,5),(3,4),(3,3),(4,3),(4,2),(4,1),
            (4,0),(5,0),(6,0),(7,0),(7,1),(6,1),(5,1),(5,2)
        ],85)],&[(0,7),(0,6),(7,10),(1,1)])
    }

    #[test]
    fn growth_no_longer_raises_the_cap_but_still_scores_length() {
        let gs = knotwind();
        let mut cfg = experiment();
        cfg.rollout.territory_cap = 2.0;
        cfg.rollout.territory_weight = 1.0;
        cfg.rollout.length_weight = 2.0;
        let mut grown = gs.clone();
        let us = &mut grown.board.snakes[0];
        us.body.push(*us.body.last().unwrap());
        us.length += 1;
        let gain = |cfg: &Settings| {
            let ctx = Context::build(&gs, Instant::now(), &Team::default(), None, cfg);
            super::super::score(&grown, &ctx, None, 0, 0)
                - super::super::score(&gs, &ctx, None, 0, 0)
        };
        assert_eq!(gain(&cfg), 2.0);
        cfg.control.duel_fixed_cap = false;
        assert_eq!(gain(&cfg), 4.0);
    }

    #[test]
    fn attack_can_outweigh_food_against_knotwind() {
        let bonus = compare(&knotwind(), [Left, Right], 5);
        // В розыгрыше с одинаковым потолком еда выигрывала 4,7 балла.
        assert!(bonus[Left as usize] > bonus[Right as usize] + 4.7);
    }

    #[test]
    #[rustfmt::skip]
    fn a_temporary_pin_can_open_up_again() {
        // 65b8ceba, ход 454. За один шаг прижим выгоднее, но за пять
        // соперник освобождает проход и лучше сохранить план с едой.
        let gs = state(11,11,snake("us",&[
            (7,5),(7,6),(7,7),(6,7),(6,6),(5,6),(4,6),(3,6),(3,7),(2,7),
            (2,8),(1,8),(1,7),(1,6),(2,6),(2,5),(1,5),(1,4),(1,3),(1,2),
            (2,2),(2,3),(2,4),(3,4),(4,4),(4,5),(5,5),(6,5)
        ],72),vec![snake("Knotwind",&[
            (6,2),(6,3),(7,3),(8,3),(9,3),(9,4),(9,5),(9,6),(10,6),(10,5),
            (10,4),(10,3),(10,2),(9,2),(9,1),(10,1),(10,0),(9,0),(8,0),(7,0)
        ],86)],&[(6,10),(2,10)]);
        let first = compare(&gs, [Down, Right], 1);
        let later = compare(&gs, [Down, Right], 5);
        assert!(first[Down as usize] > first[Right as usize]);
        assert!(later[Down as usize] < later[Right as usize]);
    }

    #[test]
    #[rustfmt::skip]
    fn a_shorter_snake_can_keep_the_pin_too() {
        // 95965d30, ход 118. Вправо можно выиграть за семь шагов.
        let mut gs = state(11,11,snake("us",&[
            (4,6),(4,5),(3,5),(2,5),(1,5),(0,5),(0,6),(0,7),(0,8),(0,9)
        ],90),vec![snake("Rusty",&[
            (4,4),(3,4),(3,3),(4,3),(5,3),(6,3),(7,3),(8,3),(8,4),(8,5),
            (9,5),(9,4),(9,3),(9,2),(9,1),(9,0),(8,0),(7,0),(6,0),(5,0),(4,0)
        ],98)],&[(0,1)]);
        let bonus = compare(&gs, [Left, Right], 5);
        assert!(bonus[Right as usize] > bonus[Left as usize]);
        gs.board.snakes.swap(0, 1);
        assert_eq!(bonus, compare(&gs, [Left, Right], 5));
    }

    #[test]
    fn food_depends_on_arrival_order_hunger_and_both_heads() {
        let mut b = state(
            9,
            7,
            snake("us", &[(2, 3), (2, 2), (2, 1)], 80),
            vec![snake("other", &[(6, 3), (6, 2), (6, 1)], 80)],
            &[(3, 3)],
        )
        .board;
        let s = Search {
            space: 0.0,
            food: 4.0,
            horizon: 2,
            ..search()
        };
        let value = |b: &Board| s.position(b, &Grid::build(b, |_| 0));
        assert_eq!(value(&b), 4.0);
        b.food[0].x = 4;
        assert_eq!(value(&b), 2.0, "при равенстве клетка спорная");
        b.snakes[1].body.push(crate::api::Coord::new(6, 0));
        b.snakes[1].length += 1;
        assert_eq!(value(&b), 1.0, "соперник длиннее и успевает раньше голода");
        b.snakes[1].health = 1;
        assert_eq!(value(&b), 2.0, "не доживёт до еды");
        b.snakes[1].health = 2;
        assert_eq!(value(&b), 1.0, "еда на последнем ходу доступна");
        b.food[0].y = 5;
        assert_eq!(value(&b), 2.0, "за горизонтом");
    }

    #[test]
    fn no_adjustment_when_hungry_in_groups_or_out_of_time() {
        let cfg = experiment();
        let candidates = pair([Left, Right]);
        let mut gs = knotwind();
        let mut ctx = Context::build(&gs, Instant::now(), &Team::default(), None, &cfg);
        assert!(ahead(&ctx));
        assert!(bonuses(&ctx, &candidates[..1]).is_none());
        ctx.deadline = Instant::now();
        assert!(bonuses(&ctx, &candidates).is_none());
        let expired = Search {
            deadline: Instant::now(),
            ..search()
        };
        assert!(
            expired
                .after(
                    &gs.board,
                    &Grid::build(&gs.board, |_| 0),
                    Left,
                    5,
                    0.0,
                    28.0
                )
                .is_none()
        );
        let check = |gs: &GameState| {
            let ctx = Context::build(gs, Instant::now(), &Team::default(), None, &cfg);
            assert!(!ahead(&ctx));
            assert!(bonuses(&ctx, &candidates).is_none());
        };
        gs.you.health = 2;
        gs.board.snakes[0].health = 2;
        check(&gs);
        let mut gs = knotwind();
        gs.board
            .snakes
            .push(snake("third", &[(0, 10), (0, 9), (0, 8)], 80));
        check(&gs);
    }
}
