//! В тесноте проверяем совместные ответы всех остальных змеек.
//! После одновременного хода можно заново выбрать свой путь отхода.

use crate::api::Board;
use crate::context::{Context, Danger, MoveInfo};
use crate::geometry::Direction;
use crate::grid::{Grid, UNREACHABLE};
use crate::sim;
use std::cmp::Reverse;

pub(super) fn safer_move(ctx: &Context, planned: Direction, depth: u32) -> Option<Direction> {
    let board = &ctx.state.board;
    if depth == 0 || !matches!(board.snakes.len(), 3 | 4) || ctx.time_left().is_zero() {
        return None;
    }
    let choice = ctx.move_info(planned);
    let urgent = ctx.nearest_food_distance().filter(|&distance| {
        ctx.me.health <= i32::from(distance).saturating_add(ctx.settings.eat.health_margin)
    });
    let race = board.snakes.len() == 4
        && urgent.is_some_and(|distance| {
            food_distance(ctx, choice, false) == distance
                && food_distance(ctx, choice, true) == UNREACHABLE
        });
    if !race && !under_pressure(ctx, choice) {
        return None;
    }
    let viable = survives(ctx, board, planned, depth)?;
    if viable && !race {
        return None;
    }
    let mut alternatives = ctx.moves.each_ref();
    alternatives.sort_unstable_by_key(|m| {
        (
            urgent.map(|_| (food_distance(ctx, m, true), food_distance(ctx, m, false))),
            Reverse(m.space),
        )
    });
    for m in alternatives {
        if m.dir == planned || m.danger() != Danger::Safe {
            continue;
        }
        // Сам риск проиграть гонку оправдывает замену только при наличии
        // достижимой запасной еды, к которой мы успеваем первыми.
        if viable && (food_distance(ctx, m, true) == UNREACHABLE || m.space < ctx.me.length) {
            continue;
        }
        // В тесноте не меняем путь к еде на гарантированный голод.
        if urgent.is_some()
            && food_distance(ctx, choice, false) != UNREACHABLE
            && food_distance(ctx, m, false) == UNREACHABLE
        {
            continue;
        }
        if survives(ctx, board, m.dir, depth)? {
            return (!ctx.time_left().is_zero()).then_some(m.dir);
        }
    }
    None
}

fn under_pressure(ctx: &Context, m: &MoveInfo) -> bool {
    let exits = m
        .target
        .neighbors()
        .into_iter()
        .filter(|&p| p != ctx.me.head && ctx.grid.passable_at(p, 2))
        .count();
    if exits <= 1 || m.space < ctx.me.length || m.danger() != Danger::Safe {
        return true;
    }
    // Край или тело с одной стороны, голова с другой. На открытом поле
    // опасны параллельное движение и одновременное сближение двух голов.
    let mut nearby = 0;
    for snake in &ctx.state.board.snakes {
        if snake.id != ctx.me.id
            && snake.head.manhattan(m.target) <= ctx.settings.safety.max_distance
        {
            nearby += 1;
            if exits == 2 || nearby >= 2 || sim::default_move(snake) == m.dir {
                return true;
            }
        }
    }
    false
}

fn food_distance(ctx: &Context, m: &MoveInfo, require_lead: bool) -> u16 {
    ctx.state
        .board
        .food
        .iter()
        .filter_map(|&food| {
            let turns = m.distance_to(&ctx.grid, food).checked_add(1)?;
            (i32::from(turns) <= ctx.me.health
                && (!require_lead
                    || ctx.opponents.iter().enumerate().all(|(i, other)| {
                        let rival = ctx.opp_distance(i, food);
                        turns < rival || (turns == rival && ctx.me.length > other.length)
                    })))
            .then_some(turns)
        })
        .min()
        .unwrap_or(UNREACHABLE)
}

/// На последнем шаге достаточно проверить головы у клетки назначения
/// и место для тела. При встрече на еде обе головы растут одновременно.
fn survives(ctx: &Context, board: &Board, dir: Direction, depth: u32) -> Option<bool> {
    if ctx.time_left().is_zero() {
        return None;
    }
    let Some(me) = board.snakes.iter().position(|s| s.id == ctx.me.id) else {
        return Some(false);
    };
    let us = &board.snakes[me];
    let cell = us.head.step(dir);
    let peace = !ctx.allies.is_empty()
        && board
            .snakes
            .iter()
            .any(|s| ctx.opponents.iter().any(|o| s.id == o.id));
    if (us.health <= 1 && !board.food.contains(&cell))
        || board.snakes.iter().any(|s| {
            s.id != us.id
                && s.head.is_adjacent(cell)
                && (s.length >= us.length || (peace && ctx.allies.iter().any(|a| a.id == s.id)))
        })
    {
        return Some(false);
    }
    let grid = Grid::build(board, |_| 0);
    if !grid.passable_at(cell, 1) {
        return Some(false);
    }
    if depth == 1 {
        return Some(grid.has_space(cell, 1, us.length));
    }

    for next in replies(board, &grid, me, dir) {
        if !next.snakes.iter().any(|s| s.id == us.id) {
            return Some(false);
        }
        if next.snakes.len() == 1 {
            continue;
        }
        let mut found = false;
        for d in Direction::ALL {
            if survives(ctx, &next, d, depth - 1)? {
                found = true;
                break;
            }
        }
        if !found {
            return Some(false);
        }
    }
    Some(true)
}

/// Совместные ответы на фиксированный ход для Standard с 2–4 змейками.
pub(super) fn replies(
    board: &Board,
    grid: &Grid,
    me: usize,
    dir: Direction,
) -> impl Iterator<Item = Board> {
    // До трёх соперников, обычно не более трёх ходов на каждого. Если
    // легального ответа нет, движок всё равно перемещает змейку.
    let mut choices = [[Direction::Up; 4]; 4];
    let mut counts = [0; 4];
    let mut combinations = 1;
    for (i, snake) in board.snakes.iter().enumerate() {
        if i == me {
            choices[i][0] = dir;
            counts[i] = 1;
            continue;
        }
        for d in Direction::ALL {
            if grid.passable_at(snake.head.step(d), 1) {
                choices[i][counts[i]] = d;
                counts[i] += 1;
            }
        }
        if counts[i] == 0 {
            choices[i][0] = sim::default_move(snake);
            counts[i] = 1;
        }
        combinations *= counts[i];
    }
    (0..combinations).map(move |mut combination| {
        let mut moves = [dir; 4];
        for i in 0..board.snakes.len() {
            moves[i] = choices[i][combination % counts[i]];
            combination /= counts[i];
        }
        let mut next = board.clone();
        sim::step(&mut next, &moves[..board.snakes.len()]);
        next
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::GameState;
    use crate::team::Team;
    use crate::testkit::{snake, state};
    use Direction::*;
    use std::time::Instant;

    fn pinch() -> GameState {
        // После хода вниз вдоль стены остаются две клетки. Каждый
        // противник перекрывает только свою, вдвоём они закрывают обе.
        state(
            7,
            7,
            snake("me", &[(3, 1), (3, 2), (3, 3)], 90),
            vec![
                snake("left", &[(0, 0), (0, 1), (0, 2)], 90),
                snake("right", &[(6, 0), (6, 1), (6, 2)], 90),
            ],
            &[],
        )
    }

    #[test]
    fn both_replies_together_close_the_corridor() {
        let gs = pinch();
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(ctx.move_info(Down).danger(), Danger::Safe);
        assert_eq!(survives(&ctx, &gs.board, Down, 2), Some(false));
        assert!(matches!(safer_move(&ctx, Down, 3), Some(Left | Right)));
        for i in [1, 2] {
            let mut board = gs.board.clone();
            board.snakes.remove(i);
            assert_eq!(survives(&ctx, &board, Down, 2), Some(true));
        }
    }

    #[test]
    fn no_replacement_after_deadline_or_when_disabled() {
        let gs = pinch();
        let mut ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Down, 0), None);
        ctx.deadline = Instant::now();
        assert_eq!(survives(&ctx, &gs.board, Down, 3), None);
        assert_eq!(safer_move(&ctx, Down, 3), None);
    }

    #[test]
    fn shorter_teammate_is_not_an_escape_route_until_enemies_are_gone() {
        let gs = state(
            7,
            7,
            snake("me", &[(3, 1), (3, 2), (2, 2), (2, 3)], 90),
            vec![
                snake("mate", &[(1, 1), (1, 2), (1, 3)], 90),
                snake("foe", &[(5, 1), (5, 2), (5, 3), (5, 4)], 90),
            ],
            &[],
        );
        let ctx = Context::with_team(&gs, Instant::now(), &Team::new(["mate"]));
        assert_eq!(survives(&ctx, &gs.board, Left, 1), Some(false));
        assert_eq!(safer_move(&ctx, Down, 2), None);
        let mut board = gs.board.clone();
        board.snakes.pop();
        assert_eq!(survives(&ctx, &board, Left, 1), Some(true));
    }

    #[test]
    fn hungry_fourth_snake_leaves_lost_race_only_for_reachable_food() {
        let mut gs = state(
            11,
            11,
            snake("me", &[(4, 4), (4, 3), (4, 2)], 4),
            vec![
                snake("rival", &[(5, 7), (6, 7), (7, 7)], 90),
                snake("top", &[(9, 10), (8, 10), (7, 10)], 90),
                snake("bottom", &[(10, 0), (9, 0), (8, 0)], 90),
            ],
            &[(4, 7), (0, 4)],
        );
        // Соперник заберёт ближайшую еду через один ход. Успеваем
        // к другой ровно на последнем HP, только если сразу уйти влево.
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Up, 2), Some(Left));
        gs.board.food.pop();
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(safer_move(&ctx, Up, 2), None);
    }

    #[test]
    fn a_wider_exit_cannot_replace_the_last_route_to_food() {
        let gs = state(
            7,
            7,
            snake("me", &[(3, 3), (3, 4), (3, 5)], 3),
            vec![
                snake("rival", &[(4, 2), (5, 2), (6, 2)], 90),
                snake("far", &[(6, 6), (5, 6), (4, 6)], 90),
            ],
            &[(3, 0)],
        );
        // Если соперник отвернёт, можем поесть на последнем HP.
        // Влево мы точно переживём два хода, но к еде уже не успеем.
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(survives(&ctx, &gs.board, Down, 2), Some(false));
        assert_eq!(survives(&ctx, &gs.board, Left, 2), Some(true));
        assert_eq!(food_distance(&ctx, ctx.move_info(Down), false), 3);
        assert_eq!(food_distance(&ctx, ctx.move_info(Left), false), UNREACHABLE);
        assert_eq!(safer_move(&ctx, Down, 2), None);
    }

    #[test]
    fn avoid_entering_the_gap_between_two_bodies() {
        // 123cbb0a, ход 102. Хвост PITON уходит, но извилистый
        // проход вслед за ним может перекрыть Sentinel.
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (5, 3),
                    (6, 3),
                    (7, 3),
                    (8, 3),
                    (8, 4),
                    (8, 5),
                    (9, 5),
                    (9, 4),
                ],
                79,
            ),
            vec![
                snake(
                    "PITON Hunt",
                    &[
                        (2, 2),
                        (2, 3),
                        (2, 4),
                        (3, 4),
                        (4, 4),
                        (4, 5),
                        (4, 6),
                        (5, 6),
                        (5, 5),
                        (5, 4),
                    ],
                    98,
                ),
                snake(
                    "Sentinel",
                    &[
                        (7, 5),
                        (6, 5),
                        (6, 6),
                        (6, 7),
                        (7, 7),
                        (8, 7),
                        (8, 8),
                        (7, 8),
                        (6, 8),
                    ],
                    92,
                ),
            ],
            &[(0, 2), (2, 6), (3, 7), (8, 10), (3, 6)],
        );
        let ctx = Context::new(&gs, Instant::now());
        assert!(ctx.move_info(Up).legal);
        assert_eq!(safer_move(&ctx, Up, 3), Some(Down));
    }

    #[test]
    fn two_rivals_can_cover_all_three_exits_on_an_open_board() {
        // 9e5889c3, ход 5. Если пойти вниз, Tensor из (6,6)
        // угрожает (6,7) и (7,6), а Kakemonsteret из (8,8) — (8,7).
        let mut gs = state(
            11,
            11,
            snake("me", &[(7, 8), (6, 8), (6, 9), (6, 10)], 97),
            vec![
                snake("Tensor", &[(5, 6), (5, 5), (4, 5), (3, 5)], 99),
                snake("Kakemonsteret", &[(9, 8), (9, 7), (10, 7), (10, 6)], 97),
                snake("Felersnake", &[(6, 3), (6, 2), (6, 1), (6, 0)], 97),
            ],
            &[(0, 6)],
        );
        gs.board.snakes.rotate_left(1);
        let ctx = Context::new(&gs, Instant::now());
        assert_eq!(ctx.move_info(Down).danger(), Danger::Safe);
        assert_eq!(safer_move(&ctx, Down, 2), Some(Up));
    }
}
