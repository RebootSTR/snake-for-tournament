//! Оценка обстановки: всё, что считается один раз за ход и нужно стратегиям.
//!
//! Стратегии не должны сами разбирать JSON и пересчитывать безопасность ходов:
//! они берут готовые данные из `Context`.

use std::cell::OnceCell;
use std::time::{Duration, Instant};

use crate::api::{Battlesnake, Coord, GameState};
use crate::geometry::Direction;
use crate::grid::{Grid, UNREACHABLE, count_reachable};
use crate::predict::Forecasts;
use crate::settings::{RolloutSettings, Settings};
use crate::tactics::{self, Tactics};
use crate::team::Team;

/// Кто ещё может прийти в ту же клетку в этот ход (худший из вариантов).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Contest {
    /// Никто.
    None,
    /// Только соперники короче нас: при столкновении голов они погибнут.
    Weaker,
    /// Соперник той же длины: погибнут оба.
    Equal,
    /// Соперник длиннее: погибнем мы.
    Stronger,
}

/// Опасность хода, от лучшего к худшему.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum Danger {
    Safe,
    /// Рядом с клеткой голова напарника: встретимся — он погибнет или погибнем оба.
    /// Нам это не грозит, но своих стараемся не убивать (см. `crate::team`).
    AllyRisk,
    /// Возможно столкновение голов с соперником той же длины.
    HeadDraw,
    /// Возможно столкновение голов с более длинным соперником.
    HeadLoss,
    /// Стена или тело: гарантированная смерть.
    Death,
}

#[derive(Debug, Clone)]
pub struct MoveInfo {
    pub dir: Direction,
    pub target: Coord,
    /// Клетка на поле и освободится к моменту хода.
    pub legal: bool,
    /// Кто ещё может прийти в клетку, среди **всех** змеек, включая напарников.
    pub contest: Contest,
    /// Рядом с клеткой голова напарника (только пока действует «мир», см. `Context::allies`).
    pub ally_risk: bool,
    /// В клетке еда.
    pub eats: bool,
    /// Сколько клеток достижимо после хода, включая `target`. 0 для нелегального хода.
    pub space: usize,
    /// Расстояния от `target` после хода (индекс — `Grid::index`). Пусто для нелегального.
    pub dist: Vec<u16>,
    two_turn_risk: OnceCell<bool>,
}

impl MoveInfo {
    pub fn danger(&self) -> Danger {
        if !self.legal {
            Danger::Death
        } else if self.contest == Contest::Stronger {
            Danger::HeadLoss
        } else if self.contest == Contest::Equal {
            Danger::HeadDraw
        } else if self.ally_risk {
            Danger::AllyRisk
        } else {
            Danger::Safe
        }
    }

    /// Расстояние от нашей новой головы до клетки `c` (0 — это и есть `target`).
    pub fn distance_to(&self, grid: &Grid, c: Coord) -> u16 {
        grid.index(c)
            .and_then(|i| self.dist.get(i).copied())
            .unwrap_or(UNREACHABLE)
    }
}

pub struct Context<'a> {
    pub state: &'a GameState,
    pub me: &'a Battlesnake,
    /// С кем воюем: на них охотимся, с ними соревнуемся за еду и длину.
    /// Пока на поле есть и враги, и напарники, здесь только враги. Иначе — все остальные змейки.
    pub opponents: Vec<&'a Battlesnake>,
    /// Напарники, которых стараемся не убить. Не пусто, только пока действует «мир»:
    /// на поле есть и враги, и напарники. Когда враги кончились, напарники переходят в `opponents`.
    /// Безопасность ходов (`MoveInfo::contest`, сетка) всегда учитывает всех змеек.
    pub allies: Vec<&'a Battlesnake>,
    /// Осторожная сетка: соперники, которые могут поесть в этот ход, освобождают клетки на ход позже.
    pub grid: Grid,
    /// Расстояния от нашей головы.
    pub my_dist: Vec<u16>,
    /// Расстояния от голов соперников, в порядке `opponents`.
    pub opp_dist: Vec<Vec<u16>>,
    /// Оценка четырёх ходов в порядке `Direction::ALL`.
    pub moves: [MoveInfo; 4],
    /// К этому моменту нужно закончить расчёт.
    pub deadline: Instant,
    /// Прогноз ходов других змеек. Где его использовать — `settings.forecast`.
    forecasts: Option<&'a Forecasts>,
    /// Все настройки бота (`settings.toml`).
    pub settings: &'a Settings,
    pub(crate) tactics: Tactics<'a>,
    /// Ход загона и признак мата. `check` и `play` используют один расчёт.
    pub(crate) squeeze_move: OnceCell<Option<(Direction, bool)>>,
}

impl<'a> Context<'a> {
    pub fn rollout_settings(&self) -> RolloutSettings {
        self.settings
            .rollout_for(self.state.board.snakes.len().saturating_sub(1))
    }

    /// Контекст без напарников и прогноза, с настройками по умолчанию.
    pub fn new(state: &'a GameState, received: Instant) -> Self {
        Self::with_team(state, received, &Team::default())
    }

    /// Контекст с напарниками, но без прогноза, с настройками по умолчанию.
    pub fn with_team(state: &'a GameState, received: Instant, team: &Team) -> Self {
        Self::build(state, received, team, None, Settings::defaults())
    }

    /// `received` — момент получения запроса: от него отсчитывается бюджет времени.
    /// `team` — имена змеек нашей команды. `forecasts` — прогноз ходов других змеек.
    /// `settings` — настройки бота, в том числе где опираться на прогноз (`settings.forecast`).
    pub fn build(
        state: &'a GameState,
        received: Instant,
        team: &Team,
        forecasts: Option<&'a Forecasts>,
        settings: &'a Settings,
    ) -> Self {
        let usage = &settings.forecast;
        let board = &state.board;
        let me = &state.you;
        let others: Vec<&Battlesnake> = board.snakes.iter().filter(|s| s.id != me.id).collect();
        let (mates, enemies): (Vec<&Battlesnake>, Vec<&Battlesnake>) =
            others.iter().partition(|s| team.contains(&s.name));
        // «Мир»: пока живы и враги, и напарники, воюем только с врагами.
        let peace = !mates.is_empty() && !enemies.is_empty();
        let (opponents, allies) = if peace {
            (enemies, mates)
        } else {
            (others.clone(), Vec::new())
        };

        let can_eat_now = |s: &Battlesnake| board.food.iter().any(|f| f.is_adjacent(s.head));
        let is_me = |i: usize| board.snakes[i].id == me.id;

        // Сетка для тактики: учитывает, когда уходят уже занятые сегменты.
        let optimistic = Grid::build(board, |_| 0);
        // При возможной еде сегменты за уходящим хвостом освобождаются позже.
        let opp_delay = |i: usize| u16::from(!is_me(i) && can_eat_now(&board.snakes[i]));
        let grid = Grid::build(board, opp_delay);
        // Для хода на еду учитываем и собственный рост.
        let grid_if_we_eat = Grid::build(board, |i| opp_delay(i) + u16::from(is_me(i)));

        // Может ли голова змейки `o` прийти в клетку `target` в этот ход. Без прогноза — всегда
        // (рассчитываем на худшее). С прогнозом по головам (`forecast.heads`) — если вероятность
        // не ниже `forecast.head_risk_ignore`. Ошибка здесь может стоить игры, поэтому порог низкий,
        // а прогноз осторожен, пока змейка не показала, что её ходы угадываются.
        let may_enter = |o: &Battlesnake, target: Coord| {
            o.head.is_adjacent(target)
                && (!usage.heads || probability(forecasts, o, target) >= usage.head_risk_ignore)
        };

        let moves = Direction::ALL.map(|dir| {
            let target = me.head.step(dir);
            let legal = optimistic.passable_at(target, 1);
            let eats = board.food.contains(&target);
            let contest = others
                .iter()
                .filter(|o| may_enter(o, target))
                .map(|o| match o.length.cmp(&me.length) {
                    std::cmp::Ordering::Less => Contest::Weaker,
                    std::cmp::Ordering::Equal => Contest::Equal,
                    std::cmp::Ordering::Greater => Contest::Stronger,
                })
                .max()
                .unwrap_or(Contest::None);
            let ally_risk = allies.iter().any(|a| may_enter(a, target));
            let dist = if legal {
                let g = if eats { &grid_if_we_eat } else { &grid };
                g.distances(target, 1)
            } else {
                Vec::new()
            };
            MoveInfo {
                dir,
                target,
                legal,
                contest,
                ally_risk,
                eats,
                space: count_reachable(&dist),
                dist,
                two_turn_risk: OnceCell::new(),
            }
        });

        let my_dist = grid.distances(me.head, 0);
        let opp_dist = opponents
            .iter()
            .map(|o| grid.distances(o.head, 0))
            .collect();
        let budget = state.game.timeout * settings.time.budget_percent / 100;

        Context {
            state,
            me,
            opponents,
            allies,
            grid,
            my_dist,
            opp_dist,
            moves,
            deadline: received + Duration::from_millis(budget),
            forecasts,
            settings,
            tactics: Tactics::new(board, optimistic),
            squeeze_move: OnceCell::new(),
        }
    }

    /// Вероятность, что змейка `snake` следующим ходом встанет в клетку `target`.
    /// Без прогноза по ней — 1 для соседней клетки (худший случай).
    pub fn move_probability(&self, snake: &Battlesnake, target: Coord) -> f64 {
        if snake.head.is_adjacent(target) {
            probability(self.forecasts, snake, target)
        } else {
            0.0
        }
    }

    /// Вероятность, что змейка следующим ходом приблизится к клетке `c`.
    /// `None`, если прогноз по еде выключен или по змейке нет прогноза.
    pub fn heading_toward(&self, snake: &Battlesnake, c: Coord) -> Option<f64> {
        if !self.settings.forecast.food {
            return None;
        }
        let probs = self.forecasts?.get(&snake.id)?;
        if self.settings.forecast.duel_food_routes
            && self.is_duel()
            && self.opponents[0].id == snake.id
        {
            // От цели спускаемся по уже готовым слоям BFS. Каждый первый шаг
            // считаем один раз, даже если дальше маршрут разветвляется.
            let distances = &self.opp_dist[0];
            let end = self.grid.index(c)?;
            if matches!(distances[end], 0 | UNREACHABLE) {
                return None;
            }
            let mut seen = vec![false; distances.len()];
            let mut stack = vec![end];
            seen[end] = true;
            while let Some(i) = stack.pop() {
                if distances[i] == 1 {
                    continue;
                }
                for n in self.grid.coord(i).neighbors() {
                    if let Some(j) = self.grid.index(n)
                        && !seen[j]
                        && distances[j] == distances[i] - 1
                    {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
            return Some(
                Direction::ALL
                    .into_iter()
                    .zip(probs)
                    .filter(|(d, _)| {
                        self.grid
                            .index(snake.head.step(*d))
                            .is_some_and(|i| seen[i] && distances[i] == 1)
                    })
                    .map(|(_, p)| p)
                    .sum(),
            );
        }
        let now = snake.head.manhattan(c);
        Some(
            Direction::ALL
                .iter()
                .zip(probs)
                .filter(|(d, _)| snake.head.step(**d).manhattan(c) < now)
                .map(|(_, p)| p)
                .sum(),
        )
    }

    pub fn move_info(&self, dir: Direction) -> &MoveInfo {
        &self.moves[Direction::ALL
            .iter()
            .position(|&d| d == dir)
            .expect("все направления в ALL")]
    }

    pub fn legal_moves(&self) -> impl Iterator<Item = &MoveInfo> {
        self.moves.iter().filter(|m| m.legal)
    }

    /// Безопасные на один и два хода, с простором не меньше нашей длины.
    pub fn good_moves(&self) -> impl Iterator<Item = &MoveInfo> {
        self.moves.iter().filter(|m| {
            m.danger() == Danger::Safe && m.space >= self.me.length && !self.two_turn_risk(m)
        })
    }

    pub(crate) fn two_turn_risk(&self, m: &MoveInfo) -> bool {
        let safety = &self.settings.safety;
        if !safety.two_turn || !m.legal {
            return false;
        }
        *m.two_turn_risk.get_or_init(|| {
            self.state.board.snakes.iter().any(|o| {
                o.id != self.me.id
                    && o.length >= self.me.length
                    && o.head.manhattan(m.target) <= safety.max_distance
                    && !self.time_left().is_zero()
                    && self.tactics.legal_moves(o).next().is_some()
                    && self
                        .tactics
                        .replies(self.me, m.dir, Some(o))
                        .any(|board| !tactics::has_exit(&board, &self.me.id))
            })
        })
    }

    /// На поле только мы и ещё одна змейка.
    pub fn is_duel(&self) -> bool {
        self.opponents.len() + self.allies.len() == 1
    }

    /// Длина самого длинного соперника из `opponents` (0, если соперников нет).
    pub fn longest_opponent(&self) -> usize {
        self.opponents.iter().map(|o| o.length).max().unwrap_or(0)
    }

    /// Расстояние от нашей головы до клетки.
    pub fn my_distance(&self, c: Coord) -> u16 {
        self.grid.index(c).map_or(UNREACHABLE, |i| self.my_dist[i])
    }

    /// Расстояние от головы соперника `opp` (индекс в `opponents`) до клетки.
    pub fn opp_distance(&self, opp: usize, c: Coord) -> u16 {
        self.grid
            .index(c)
            .map_or(UNREACHABLE, |i| self.opp_dist[opp][i])
    }

    /// Расстояние до ближайшей достижимой еды.
    pub fn nearest_food_distance(&self) -> Option<u16> {
        self.state
            .board
            .food
            .iter()
            .map(|&f| self.my_distance(f))
            .filter(|&d| d != UNREACHABLE)
            .min()
    }

    /// Сколько времени ещё можно потратить на расчёт.
    pub fn time_left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

/// Вероятность, что `snake` сходит в соседнюю клетку `target`, по прогнозу.
/// Нет прогноза — 1: рассчитываем на худшее.
fn probability(forecasts: Option<&Forecasts>, snake: &Battlesnake, target: Coord) -> f64 {
    let Some(probs) = forecasts.and_then(|f| f.get(&snake.id)) else {
        return 1.0;
    };
    Direction::ALL
        .iter()
        .zip(probs)
        .find(|(d, _)| snake.head.step(**d) == target)
        .map_or(0.0, |(_, &p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};

    fn ctx_for(gs: &GameState) -> Context<'_> {
        Context::new(gs, Instant::now())
    }

    #[test]
    fn walls_and_bodies_are_illegal_own_tail_is_legal() {
        // Голова (1,0) у нижней стены, хвост (0,0) слева.
        let gs = state(
            5,
            5,
            snake("me", &[(1, 0), (1, 1), (0, 1), (0, 0)], 90),
            vec![],
            &[],
        );
        let ctx = ctx_for(&gs);
        assert!(!ctx.move_info(Direction::Down).legal, "стена");
        assert!(!ctx.move_info(Direction::Up).legal, "своё тело");
        assert!(ctx.move_info(Direction::Left).legal, "свой хвост уйдёт");
        assert!(ctx.move_info(Direction::Right).legal);
    }

    #[test]
    fn own_tail_after_eating_is_illegal() {
        // Только что поели: два последних сегмента совпадают, хвост не уйдёт.
        let gs = state(
            5,
            5,
            snake("me", &[(1, 0), (1, 1), (0, 1), (0, 0), (0, 0)], 90),
            vec![],
            &[],
        );
        let ctx = ctx_for(&gs);
        assert!(!ctx.move_info(Direction::Left).legal);
    }

    #[test]
    fn head_contests_by_length() {
        // Наша голова (2,2). Соперники целятся в клетки рядом с нами.
        let gs = state(
            7,
            7,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![
                snake("short", &[(2, 4), (2, 5)], 90), // может прийти в (2,3)
                snake("long", &[(4, 2), (5, 2), (6, 2), (6, 3)], 90), // может прийти в (3,2)
                snake("equal", &[(0, 2), (0, 3), (0, 4)], 90), // может прийти в (1,2)
            ],
            &[],
        );
        let ctx = ctx_for(&gs);
        assert_eq!(ctx.move_info(Direction::Up).contest, Contest::Weaker);
        assert_eq!(ctx.move_info(Direction::Up).danger(), Danger::Safe);
        assert_eq!(ctx.move_info(Direction::Right).danger(), Danger::HeadLoss);
        assert_eq!(ctx.move_info(Direction::Left).danger(), Danger::HeadDraw);
    }

    #[test]
    fn opponent_tail_vacates_on_the_turn_they_eat() {
        // Хвост (3,2) уходит даже при еде в (5,4). При росте дублируется (3,3).
        let gs = state(
            7,
            7,
            snake("me", &[(2, 2), (1, 2), (0, 2)], 90),
            vec![snake("op", &[(4, 4), (4, 3), (3, 3), (3, 2)], 90)],
            &[(5, 4)],
        );
        let ctx = ctx_for(&gs);
        let right = ctx.move_info(Direction::Right);
        assert!(right.legal);
        assert_eq!(right.danger(), Danger::Safe);
        assert_eq!(ctx.grid.free_after(right.target), 1);
        assert_eq!(ctx.grid.free_after(Coord::new(3, 3)), 3);

        let mut board = gs.board.clone();
        assert!(crate::sim::step(&mut board, &[Direction::Right, Direction::Right]).is_empty());
    }

    #[test]
    fn teammates_are_not_opponents_while_enemies_remain() {
        // Наша голова (2,2). Короткий напарник может прийти в (2,3), длинный враг далеко.
        let gs = state(
            9,
            9,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![
                snake("mate", &[(2, 4), (2, 5)], 90),
                snake("enemy", &[(7, 7), (7, 8), (8, 8), (8, 7)], 90),
            ],
            &[],
        );
        let ctx = Context::with_team(&gs, Instant::now(), &Team::new(["Mate"]));
        let ids = |v: &[&Battlesnake]| v.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&ctx.opponents), ["enemy"]);
        assert_eq!(ids(&ctx.allies), ["mate"]);
        assert!(!ctx.is_duel());
        let up = ctx.move_info(Direction::Up);
        assert_eq!(
            up.contest,
            Contest::Weaker,
            "безопасность считает и напарника"
        );
        assert_eq!(up.danger(), Danger::AllyRisk);
        assert!(ctx.good_moves().all(|m| m.dir != Direction::Up));
    }

    #[test]
    fn longer_teammate_is_still_dangerous() {
        // Напарник длиннее нас: столкновение голов убьёт нас, мир этого не отменяет.
        let gs = state(
            9,
            9,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![
                snake("mate", &[(2, 4), (2, 5), (2, 6), (2, 7)], 90),
                snake("enemy", &[(7, 7), (7, 8)], 90),
            ],
            &[],
        );
        let ctx = Context::with_team(&gs, Instant::now(), &Team::new(["mate"]));
        assert_eq!(ctx.move_info(Direction::Up).danger(), Danger::HeadLoss);
    }

    #[test]
    fn peace_ends_when_enemies_are_gone() {
        // Остались только мы и напарник: он становится соперником.
        let gs = state(
            9,
            9,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![snake("mate", &[(2, 4), (2, 5)], 90)],
            &[],
        );
        let ctx = Context::with_team(&gs, Instant::now(), &Team::new(["mate"]));
        assert_eq!(ctx.opponents.len(), 1);
        assert!(ctx.allies.is_empty());
        assert!(ctx.is_duel());
        assert_eq!(ctx.move_info(Direction::Up).danger(), Danger::Safe);
    }

    #[test]
    fn unlikely_head_is_ignored_only_with_forecast() {
        // Длинный соперник (4,2) может прийти в (3,2) справа от нас ходом влево.
        let gs = state(
            7,
            7,
            snake("me", &[(2, 2), (2, 1), (2, 0)], 90),
            vec![snake("op", &[(4, 2), (5, 2), (6, 2), (6, 3)], 90)],
            &[],
        );
        let team = Team::default();
        let mut heads_on = Settings::default();
        heads_on.forecast.heads = true;
        let mut heads_off = Settings::default();
        heads_off.forecast.heads = false;
        let right = |f: &Forecasts, settings: &Settings| {
            Context::build(&gs, Instant::now(), &team, Some(f), settings)
                .move_info(Direction::Right)
                .danger()
        };
        // Порядок Direction::ALL: Up, Down, Left, Right.
        let goes_up: Forecasts = [("op".to_string(), [0.985, 0.005, 0.005, 0.005])].into();
        let maybe_left: Forecasts = [("op".to_string(), [0.7, 0.0, 0.3, 0.0])].into();
        assert_eq!(right(&goes_up, &heads_on), Danger::Safe);
        assert_eq!(right(&goes_up, &heads_off), Danger::HeadLoss);
        assert_eq!(right(&maybe_left, &heads_on), Danger::HeadLoss);
        assert_eq!(
            right(&Forecasts::new(), &heads_on),
            Danger::HeadLoss,
            "нет прогноза — худший случай"
        );
    }

    #[test]
    fn small_pocket_is_not_a_good_move() {
        // Справа карман из одной клетки (4,0): стена снизу и справа, тело соперника сверху.
        let gs = state(
            5,
            5,
            snake("me", &[(3, 0), (2, 0), (1, 0), (0, 0)], 90),
            vec![snake(
                "op",
                &[(4, 4), (4, 3), (4, 2), (4, 1), (3, 1), (2, 1)],
                90,
            )],
            &[],
        );
        let ctx = ctx_for(&gs);
        let right = ctx.move_info(Direction::Right);
        assert!(right.legal);
        assert!(right.space < ctx.me.length);
        assert!(ctx.good_moves().all(|m| m.dir != Direction::Right));
    }

    #[test]
    fn a_teammate_can_close_the_only_exit_on_the_second_turn() {
        // Влево — угол (0,0). Напарник может встать в (0,2) и закрыть выход через (0,1).
        let gs = state(
            7,
            7,
            snake("me", &[(1, 0), (1, 1), (2, 1)], 90),
            vec![
                snake("mate", &[(1, 2), (2, 2), (3, 2), (4, 2)], 90),
                snake("enemy", &[(6, 6), (6, 5), (5, 5)], 90),
            ],
            &[],
        );
        let team = Team::new(["mate"]);
        let ctx = Context::with_team(&gs, Instant::now(), &team);
        let left = ctx.move_info(Direction::Left);
        assert_eq!(left.danger(), Danger::Safe);
        assert!(left.space >= ctx.me.length);
        assert!(ctx.two_turn_risk(left));
        assert!(ctx.good_moves().all(|m| m.dir != Direction::Left));
        assert!(ctx.good_moves().any(|m| m.dir == Direction::Right));

        let mut settings = Settings::default();
        settings.safety.two_turn = false;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert!(ctx.good_moves().any(|m| m.dir == Direction::Left));
    }
}
