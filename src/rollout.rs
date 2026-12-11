//! Розыгрыш стратегий на несколько ходов вперёд (`SPEC.md`, разделы 3.4 и 3.5).
//!
//! Каждый ход для каждой нашей стратегии разыгрываем `rollout.depth` ходов на симуляторе
//! (`crate::sim`). Мы ходим этой стратегией, а когда ей нечего предложить — обычным выбором
//! по приоритету (`brain::decide`). Другие змейки ходят по своим стратегиям-лидерам из прогноза
//! (`Predictor::rollout_model`) и видят разыгрываемое поле, в том числе наши ходы. Позицию
//! в конце оцениваем (`score`) и выбираем стратегию с лучшей оценкой. При равенстве побеждает
//! та, что лучше по своей сути, то есть раньше по обычному приоритету. Делаем только первый ход:
//! на следующем ходу всё повторится с новыми данными.
//!
//! Время: если бюджет хода (`Context::deadline`) кончился, решаем по уже разыгранным стратегиям.
//! Первой разыгрывается обычная, поэтому хуже обычного выбора розыгрыш не станет из-за времени.

use std::cmp::Reverse;
use std::time::Instant;

use crate::api::{Coord, GameState};
use crate::brain::{self, Decision};
use crate::context::Context;
use crate::geometry::Direction;
use crate::grid;
use crate::predict::{self, Model, Predictor};
use crate::settings::{RolloutSettings, Settings};
use crate::sim;
use crate::strategy::Strategy;
use crate::team::Team;

/// Всё, что нужно розыгрышу помимо обстановки.
pub struct Inputs<'a> {
    /// Наши стратегии (`strategies.enabled`).
    pub strategies: &'a [Box<dyn Strategy>],
    /// Модели прогноза: по ним ходят другие змейки.
    pub models: &'a [Model],
    /// Прогноз этой игры: веса моделей каждой змейки.
    pub predictor: &'a Predictor,
    /// Наша команда.
    pub team: &'a Team,
}

/// Итог розыгрыша одной стратегии.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub strategy: &'static str,
    /// Приоритет стратегии по `check` в этой обстановке (0 — сейчас не нужна).
    pub priority: u32,
    /// Наш первый ход.
    pub first: Direction,
    /// На каком ходу розыгрыша мы погибли (1 — сразу после первого хода).
    pub died_at: Option<u32>,
    pub score: f64,
    /// Разыгранное будущее: на каждом ходу розыгрыша — куда пошла голова каждой змейки (id, клетка).
    /// Для разбора и просмотра игр; бот это не использует.
    pub trace: Vec<Vec<(String, Coord)>>,
}

/// Чем кончился один розыгрыш.
struct Played {
    died_at: Option<u32>,
    score: f64,
    trace: Vec<Vec<(String, Coord)>>,
}

/// Ход бота: с розыгрышем, если он включён (`rollout.enabled`), иначе обычный выбор по приоритету.
pub fn decide_move(ctx: &Context, inputs: &Inputs) -> Decision {
    if ctx.settings.rollout.enabled {
        decide(ctx, inputs).0
    } else {
        brain::decide(ctx, inputs.strategies)
    }
}

/// Выбор стратегии розыгрышем. Возвращает решение и итоги розыгрышей в порядке проверки.
pub fn decide(ctx: &Context, inputs: &Inputs) -> (Decision, Vec<Outcome>) {
    let usual = brain::decide(ctx, inputs.strategies);
    let any_legal = ctx.legal_moves().next().is_some();

    // Порядок проверки — обычный приоритет: сначала стратегия, которая выбрала ход сейчас,
    // затем остальные по `check`, а не нужные сейчас — в конце.
    let mut order: Vec<(u32, usize, &dyn Strategy)> = inputs
        .strategies
        .iter()
        .enumerate()
        .map(|(i, s)| (s.check(ctx).unwrap_or(0), i, s.as_ref()))
        .collect();
    order.sort_by_key(|&(p, i, s)| (s.name() != usual.strategy, Reverse(p), i));

    let me = ctx.me.id.as_str();
    let team_game = inputs.predictor.is_team_game();
    let opponent_models: Vec<(String, usize)> = ctx
        .state
        .board
        .snakes
        .iter()
        .filter(|s| s.id != me)
        .map(|s| {
            (
                s.id.clone(),
                inputs.predictor.rollout_model(&s.id, inputs.models),
            )
        })
        .collect();
    let opponents = Opponents {
        models: inputs.models,
        chosen: &opponent_models,
        me,
        team: inputs.team,
        team_game,
        settings: ctx.settings,
    };

    let mut outcomes = Vec::new();
    for (priority, _, strategy) in order {
        if ctx.time_left().is_zero() {
            break;
        }
        let first = strategy
            .play(ctx)
            .filter(|&d| !any_legal || ctx.move_info(d).legal)
            .unwrap_or(usual.dir);
        let Some(played) = play_out(ctx, strategy, first, inputs, &opponents) else {
            break;
        };
        outcomes.push(Outcome {
            strategy: strategy.name(),
            priority,
            first,
            died_at: played.died_at,
            score: played.score,
            trace: played.trace,
        });
    }

    // Лучшая оценка; при равенстве — первая по порядку проверки.
    let best = outcomes
        .iter()
        .fold(None::<&Outcome>, |best, o| match best {
            Some(b) if b.score >= o.score => Some(b),
            _ => Some(o),
        });
    let decision = match best {
        Some(b) => Decision {
            dir: b.first,
            strategy: b.strategy,
            priority: b.priority,
        },
        None => usual,
    };
    (decision, outcomes)
}

/// Для проверки отложенной идеи (`SPEC.md`, раздел 6): на каком ходу розыгрыша мы погибнем,
/// если первым сделаем ход `first`, а дальше будем ходить обычным выбором по приоритету.
/// Бот это не использует.
pub fn died_after_first(ctx: &Context, inputs: &Inputs, first: Direction) -> Option<u32> {
    let me = ctx.me.id.as_str();
    let chosen: Vec<(String, usize)> = ctx
        .state
        .board
        .snakes
        .iter()
        .filter(|s| s.id != me)
        .map(|s| {
            (
                s.id.clone(),
                inputs.predictor.rollout_model(&s.id, inputs.models),
            )
        })
        .collect();
    let opponents = Opponents {
        models: inputs.models,
        chosen: &chosen,
        me,
        team: inputs.team,
        team_game: inputs.predictor.is_team_game(),
        settings: ctx.settings,
    };
    play_out(ctx, &Usual, first, inputs, &opponents).and_then(|p| p.died_at)
}

/// «Стратегия», которая сама хода не предлагает: в розыгрыше ходим обычным выбором.
struct Usual;

impl Strategy for Usual {
    fn name(&self) -> &'static str {
        "usual"
    }
    fn check(&self, _ctx: &Context) -> Option<u32> {
        None
    }
    fn play(&self, _ctx: &Context) -> Option<Direction> {
        None
    }
}

/// Как ходят другие змейки в розыгрыше.
struct Opponents<'a> {
    models: &'a [Model],
    /// Модель каждой змейки по id.
    chosen: &'a [(String, usize)],
    me: &'a str,
    team: &'a Team,
    team_game: bool,
    settings: &'a Settings,
}

impl Opponents<'_> {
    fn model_for(&self, id: &str) -> &Model {
        let i = self
            .chosen
            .iter()
            .find(|(sid, _)| sid == id)
            .map_or(0, |&(_, i)| i);
        &self.models[i]
    }
}

/// Разыграть стратегию, или `None`, если вышло время.
fn play_out(
    ctx: &Context,
    strategy: &dyn Strategy,
    first: Direction,
    inputs: &Inputs,
    opponents: &Opponents,
) -> Option<Played> {
    let w = &ctx.settings.rollout;
    let me = opponents.me;
    let mut gs = ctx.state.clone();
    // Сколько змеек заведомо ниже нас по месту: выбыли раньше нас или вместе с нами, но короче.
    let mut below = 0;
    let mut enemies_left = ctx.opponents.len();
    let mut kills = 0;
    let mut died_at = None;
    let mut trace = Vec::new();
    for step in 1..=w.depth {
        if Instant::now() >= ctx.deadline {
            return None;
        }
        let moves: Vec<Direction> = gs
            .board
            .snakes
            .iter()
            .map(|s| {
                if s.id != me {
                    let model = opponents.model_for(&s.id);
                    predict::model_move(
                        &gs,
                        s,
                        model,
                        me,
                        opponents.team,
                        opponents.team_game,
                        opponents.settings,
                    )
                } else if step == 1 {
                    first
                } else {
                    our_move(&gs, strategy, inputs, ctx)
                }
            })
            .collect();
        if Instant::now() >= ctx.deadline {
            return None;
        }
        trace.push(
            gs.board
                .snakes
                .iter()
                .zip(&moves)
                .map(|(s, &d)| (s.id.clone(), s.head.step(d)))
                .collect(),
        );
        let out = sim::advance(&mut gs, &moves);
        if let Some(mine) = out.iter().find(|e| e.id == me) {
            // При одновременном выбывании рассчитываем на худшее (SPEC.md, раздел 2):
            // ниже нас только те, кто короче.
            below += out
                .iter()
                .filter(|e| e.id != me && e.length < mine.length)
                .count();
            died_at = Some(step);
            break;
        }
        below += out.len();
        let enemies_out = out
            .iter()
            .filter(|e| !ctx.allies.iter().any(|a| a.id == e.id))
            .count();
        // Пока враг был жив в начале хода, выбывший вместе с ним напарник очков не добавляет.
        kills += if enemies_left == 0 {
            out.len()
        } else {
            enemies_out
        };
        enemies_left -= enemies_out;
        if gs.board.snakes.len() <= 1 {
            break;
        }
    }
    Some(Played {
        died_at,
        score: score(&gs, me, died_at, below, kills, w),
        trace,
    })
}

/// Наш ход в розыгрыше: стратегия `strategy`, а если ей нечего предложить — обычный выбор.
fn our_move(
    gs: &GameState,
    strategy: &dyn Strategy,
    inputs: &Inputs,
    previous: &Context,
) -> Direction {
    let mut ctx = Context::build(gs, Instant::now(), inputs.team, None, previous.settings);
    ctx.deadline = previous.deadline;
    let any_legal = ctx.legal_moves().next().is_some();
    strategy
        .play(&ctx)
        .filter(|&d| !any_legal || ctx.move_info(d).legal)
        .unwrap_or_else(|| brain::decide(&ctx, inputs.strategies).dir)
}

/// Оценка позиции в конце розыгрыша (`SPEC.md`, 3.5). Гибель хуже любой живой позиции;
/// из гибелей лучше та, где выше место, а при равном месте — более поздняя. Живая позиция —
/// территория, длина против самой длинной соседки, здоровье и выбывшие враги.
fn score(
    gs: &GameState,
    me: &str,
    died_at: Option<u32>,
    below: usize,
    kills: usize,
    w: &RolloutSettings,
) -> f64 {
    if let Some(step) = died_at {
        return -1e9 + 1e6 * below as f64 + f64::from(step);
    }
    let Some(i) = gs.board.snakes.iter().position(|s| s.id == me) else {
        return -1e9;
    };
    let mine = &gs.board.snakes[i];
    let mut territory = grid::territory(&gs.board)[i] as f64;
    // Территория сверх запаса (`territory_cap` × наша длина) ничего не добавляет: розыгрыш
    // должен уводить от ловушек, а не менять цели стратегий. 0 — без ограничения.
    if w.territory_cap > 0.0 {
        territory = territory.min(w.territory_cap * mine.body.len() as f64);
    }
    let longest_other = gs
        .board
        .snakes
        .iter()
        .filter(|s| s.id != me)
        .map(|s| s.body.len())
        .max()
        .unwrap_or(0);
    w.territory_weight * territory
        + w.length_weight * (mine.body.len() as f64 - longest_other as f64)
        + w.health_weight * f64::from(mine.health)
        + w.kill_weight * kills as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predict::library;
    use crate::settings::Settings;
    use crate::strategy;
    use crate::testkit::{snake, state};

    fn inputs<'a>(
        strategies: &'a [Box<dyn Strategy>],
        models: &'a [Model],
        predictor: &'a Predictor,
        team: &'a Team,
    ) -> Inputs<'a> {
        Inputs {
            strategies,
            models,
            predictor,
            team,
        }
    }

    #[test]
    fn rollout_sees_the_dead_end_that_priority_walks_into() {
        // Поле 7x7. Еда (6,0) в тупике нижнего ряда: коридор (4,0)–(6,0) шириной в клетку,
        // сверху его закрывает тело длинного соперника, которое освободится нескоро.
        // В коридоре 3 клетки при нашей длине 3, поэтому простор считает ход вправо хорошим,
        // и `eat` идёт к еде. Развернуться в коридоре нельзя: через 4 хода гибель.
        // Розыгрыш это видит и выбирает `survive`: вверх, в открытую часть поля.
        let gs = state(
            7,
            7,
            snake("me", &[(3, 0), (2, 0), (1, 0)], 80),
            vec![snake(
                "op",
                &[
                    (6, 2),
                    (6, 1),
                    (5, 1),
                    (4, 1),
                    (4, 2),
                    (4, 3),
                    (4, 4),
                    (4, 5),
                    (4, 6),
                ],
                80,
            )],
            &[(6, 0)],
        );
        let mut settings = Settings::default();
        settings.rollout.enabled = true;
        let strategies = strategy::select(Some("eat,hunt,survive")).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        let usual = brain::decide(&ctx, &strategies);
        assert_eq!((usual.strategy, usual.dir), ("eat", Direction::Right));

        let (decision, outcomes) = decide(&ctx, &inputs(&strategies, &models, &predictor, &team));
        assert_eq!(outcomes.len(), strategies.len(), "{outcomes:?}");
        assert_eq!(outcomes[0].strategy, "eat", "первой — обычная");
        assert!(outcomes[0].died_at.is_some(), "{outcomes:?}");
        assert_eq!(
            (decision.strategy, decision.dir),
            ("survive", Direction::Up)
        );
        let chosen = outcomes.iter().find(|o| o.strategy == "survive").unwrap();
        assert_eq!(chosen.died_at, None, "{outcomes:?}");
    }

    #[test]
    fn equal_outcomes_keep_the_usual_choice() {
        // Пустое поле без соперников и еды: все стратегии равнозначны — ход обычный.
        let gs = state(
            7,
            7,
            snake("me", &[(3, 3), (3, 2), (3, 1)], 80),
            vec![],
            &[],
        );
        let mut settings = Settings::default();
        settings.rollout.enabled = true;
        let strategies = strategy::select(None).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        let usual = brain::decide(&ctx, &strategies);
        let decision = decide_move(&ctx, &inputs(&strategies, &models, &predictor, &team));
        assert_eq!(decision, usual);
    }

    #[test]
    fn disabled_rollout_is_the_usual_choice() {
        let gs = state(
            7,
            7,
            snake("me", &[(3, 3), (3, 2), (3, 1)], 80),
            vec![snake("op", &[(5, 5), (5, 6), (6, 6)], 80)],
            &[(0, 6)],
        );
        let mut settings = Settings::default();
        settings.rollout.enabled = false;
        let strategies = strategy::select(None).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::default();
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        let decision = decide_move(&ctx, &inputs(&strategies, &models, &predictor, &team));
        assert_eq!(decision, brain::decide(&ctx, &strategies));
    }

    #[test]
    fn territory_beyond_the_cap_adds_nothing() {
        // Одна змейка длины 3 на пустом поле 7x7: её территория — все клетки, кроме головы (48),
        // клетки тела тоже освобождаются со временем.
        let gs = state(
            7,
            7,
            snake("me", &[(3, 3), (3, 2), (3, 1)], 100),
            vec![],
            &[],
        );
        let mut w = RolloutSettings {
            territory_weight: 1.0,
            length_weight: 0.0,
            health_weight: 0.0,
            ..RolloutSettings::default()
        };
        w.territory_cap = 0.0;
        assert_eq!(score(&gs, "me", None, 0, 0, &w), 48.0);
        w.territory_cap = 2.0;
        assert_eq!(score(&gs, "me", None, 0, 0, &w), 6.0, "не больше 2 × длина");
    }

    #[test]
    fn death_is_worse_than_any_position_and_later_death_is_better() {
        let w = RolloutSettings::default();
        let gs = state(7, 7, snake("me", &[(3, 3), (3, 2), (3, 1)], 1), vec![], &[]);
        let alive = score(&gs, "me", None, 0, 0, &w);
        let early = score(&gs, "me", Some(1), 0, 0, &w);
        let late = score(&gs, "me", Some(4), 0, 0, &w);
        let higher_place = score(&gs, "me", Some(1), 1, 0, &w);
        assert!(alive > late && late > early, "{alive} {late} {early}");
        assert!(higher_place > late, "место важнее времени гибели");
    }

    #[test]
    fn rollout_rewards_eliminations_of_enemies_only_until_peace_ends() {
        let strategies = strategy::select(Some("survive")).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::new(["mate"]);
        let inputs = inputs(&strategies, &models, &predictor, &team);
        let bonus = |ally_health| {
            let gs = state(
                7,
                7,
                snake("me", &[(3, 3), (3, 2), (3, 1)], 90),
                vec![
                    snake("mate", &[(0, 0), (1, 0), (2, 0)], ally_health),
                    snake("enemy", &[(6, 6), (5, 6), (4, 6)], 1),
                ],
                &[],
            );
            let score_with = |weight| {
                let mut settings = Settings::default();
                settings.rollout.depth = 2;
                settings.rollout.kill_weight = weight;
                let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
                decide(&ctx, &inputs).1[0].score
            };
            score_with(8.0) - score_with(0.0)
        };
        assert_eq!(
            bonus(1),
            8.0,
            "одновременное выбывание: засчитан только враг"
        );
        assert_eq!(bonus(2), 16.0, "на следующем ходу мир уже закончился");
    }
}
