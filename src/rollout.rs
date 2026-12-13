//! Розыгрыш стратегий на несколько ходов вперёд (`SPEC.md`, разделы 3.4 и 3.5).
//!
//! Каждый ход для каждой нашей стратегии разыгрываем `rollout.depth` ходов на симуляторе
//! (`crate::sim`). Мы ходим этой стратегией, а когда ей нечего предложить — обычным выбором
//! по приоритету (`brain::decide`). Другие змейки ходят по своим стратегиям-лидерам из прогноза
//! (`Predictor::rollout_model`) и видят разыгрываемое поле, в том числе наши ходы. Позицию
//! в конце оцениваем (`score`) и выбираем стратегию с лучшей оценкой. При равенстве побеждает
//! та, что лучше по своей сути, то есть раньше по обычному приоритету. Делаем только первый ход:
//! на следующем ходу всё повторится с новыми данными.
//! В дуэли доступны отдельная модель соперника, добавление всех безопасных первых
//! ходов и перебор первых ответов. Незаконченный уровень не влияет на решение.
//! Если эта оценка выбирает атаку, сравниваем и розыгрыши против соперника, который теснит нас.
//!
//! Время: если бюджет хода (`Context::deadline`) кончился, решаем по уже разыгранным стратегиям.
//! Первой разыгрывается обычная, поэтому хуже обычного выбора розыгрыш не станет из-за времени.

use std::cmp::Reverse;
use std::time::Instant;

use crate::api::{Board, Coord, GameState};
use crate::brain::{self, Decision};
use crate::context::{Context, Danger};
use crate::geometry::Direction;
use crate::grid;
use crate::predict::{self, Model, Predictor};
use crate::settings::Settings;
use crate::sim;
use crate::strategy::Strategy;
use crate::tactics;
use crate::team::Team;

mod access;
mod chain;
mod control;
mod duel;
mod group;
mod growth;
mod position;
mod replies;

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
    /// Используется для разбора игр и проверки прогноза встречи голов в дуэли.
    pub trace: Vec<Vec<(String, Coord)>>,
}

impl Outcome {
    fn predicts_head_win(&self) -> bool {
        self.died_at.is_none()
            && self
                .trace
                .last()
                .is_some_and(|step| matches!(step.as_slice(), [(_, a), (_, b)] if a == b))
    }
}

/// Чем кончился один розыгрыш.
struct Played {
    died_at: Option<u32>,
    score: f64,
    trace: Vec<Vec<(String, Coord)>>,
}

/// Ход бота: с розыгрышем, если он включён (`rollout.enabled`), иначе обычный выбор по приоритету.
pub fn decide_move(ctx: &Context, inputs: &Inputs) -> Decision {
    decide_live(ctx, inputs).0
}

/// Возвращаем и уже рассчитанные линии. В отличие от `decide`, не запускаем
/// дополнительный розыгрыш для объяснения хода, заменённого защитой.
pub(crate) fn decide_live(ctx: &Context, inputs: &Inputs) -> (Decision, Vec<Outcome>) {
    if ctx.rollout_settings().enabled {
        choose(ctx, inputs, false)
    } else {
        (brain::decide(ctx, inputs.strategies), Vec::new())
    }
}

/// Выбор стратегии розыгрышем. Возвращает решение и итоги розыгрышей в порядке проверки.
pub fn decide(ctx: &Context, inputs: &Inputs) -> (Decision, Vec<Outcome>) {
    choose(ctx, inputs, true)
}

fn choose(ctx: &Context, inputs: &Inputs, explain_guard: bool) -> (Decision, Vec<Outcome>) {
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
    for &(priority, _, strategy) in &order {
        if ctx.time_left().is_zero() {
            break;
        }
        let first = strategy
            .play(ctx)
            .filter(|&d| !any_legal || ctx.move_info(d).legal)
            .unwrap_or(usual.dir);
        let Some(played) = play_out(ctx, strategy, first, inputs, &opponents, Reply::Forecast)
        else {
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

    // В тесноте все стратегии могут предлагать один и тот же обход вдоль стены.
    // Дадим шанс и другим безопасным выходам до проверки ответного прижима.
    let defend = defending(ctx);
    let access = access::bonuses(ctx);
    let intercept = control::intercept(ctx);
    let pin = control::pin(ctx);
    let chain = chain::bonuses(ctx);
    let reserve = if outcomes.len() == order.len() && ctx.settings.control.duel_reserve_weight > 0.0
    {
        best_outcome(&outcomes).and_then(|best| position::reserve(ctx, best.first))
    } else {
        None
    };
    let expand = ctx.is_duel()
        && ctx.settings.control.duel_all_moves
        && ctx
            .good_moves()
            .any(|m| !outcomes.iter().any(|o| o.first == m.dir));
    let all_exits = expand || defend || access.is_some() || reserve.is_some();
    let original_count = outcomes.len();
    let extra = [intercept, pin, chain];
    if (all_exits || extra.iter().any(Option::is_some)) && outcomes.len() == order.len() {
        for m in ctx.good_moves() {
            // Добавляем только проверенные направления с положительной поправкой.
            if !all_exits && !extra.into_iter().flatten().any(|s| s[m.dir as usize] > 0.0) {
                continue;
            }
            if outcomes.iter().any(|o| o.first == m.dir) {
                continue;
            }
            let Some(played) = play_out(ctx, &Usual, m.dir, inputs, &opponents, Reply::Forecast)
            else {
                break;
            };
            order.push((0, order.len(), &Usual));
            outcomes.push(Outcome {
                strategy: Usual.name(),
                priority: 0,
                first: m.dir,
                died_at: played.died_at,
                score: played.score,
                trace: played.trace,
            });
        }
    }

    // Дополнительный прогноз нужен и тогда, когда бонус может сменить лучший ход.
    let control = [
        control::bonuses(ctx, &outcomes),
        access,
        intercept,
        pin,
        chain,
        reserve,
        position::bonuses(ctx, &outcomes),
    ]
    .into_iter()
    .flatten()
    .reduce(|a, b| std::array::from_fn(|i| a[i] + b[i]));
    let check_extra = all_exits || outcomes.len() > original_count;
    let branch = ctx.is_duel()
        && ctx.settings.control.duel_reply_depth > 0
        && outcomes.len() == order.len()
        && outcomes.iter().any(|o| o.first != outcomes[0].first);
    let mut checked_pressure = false;
    if best_outcome(&outcomes).is_some_and(|best| {
        check_extra
            || branch
            || outcomes.iter().any(|o| o.first != best.first)
                && (control.is_some_and(|bonus| {
                    outcomes.iter().any(|o| {
                        bonus[o.first as usize] > bonus[best.first as usize]
                            && o.died_at.is_none()
                            && o.score + bonus[o.first as usize]
                                >= best.score + bonus[best.first as usize]
                    })
                }) || matches!(best.strategy, "hunt" | "squeeze")
                    // Даже поход за едой может выиграть в прогнозе лишь потому,
                    // что через несколько шагов соперник сам идёт под нашу голову.
                    || (ctx.settings.control.duel_check_head_win
                        && ctx.is_duel()
                        && best.predicts_head_win())
                    || ctx.opponents.iter().any(|o| {
                        o.length < ctx.me.length
                            && o.head.is_adjacent(ctx.move_info(best.first).target)
                    }))
    }) {
        // Сравниваем стратегии по тем же условиям. Если времени не хватило на все,
        // оставляем полностью рассчитанное сравнение по прогнозу.
        let pressed: Option<Vec<_>> = outcomes
            .iter()
            .zip(&order)
            .map(|(outcome, (_, _, strategy))| {
                play_out(
                    ctx,
                    *strategy,
                    outcome.first,
                    inputs,
                    &opponents,
                    Reply::Pressure,
                )
            })
            .collect();
        if let Some(pressed) = pressed {
            checked_pressure = true;
            for (outcome, pressure) in outcomes.iter_mut().zip(pressed) {
                if pressure.score < outcome.score {
                    outcome.died_at = pressure.died_at;
                    outcome.score = pressure.score;
                    outcome.trace = pressure.trace;
                }
            }
            if branch {
                replies::refine(ctx, inputs, &opponents, &mut outcomes, &order);
            }
            for outcome in &mut outcomes {
                // Сравниваем позиции только после полного расчёта всех вариантов.
                if outcome.died_at.is_none()
                    && let Some(bonuses) = &control
                {
                    outcome.score += bonuses[outcome.first as usize];
                }
            }
        }
    }

    if check_extra && !checked_pressure {
        outcomes.truncate(original_count);
    }

    let mut decision =
        match choose_with_escape(ctx, inputs, &opponents, &mut outcomes, checked_pressure) {
            Some(b) => Decision {
                dir: b.first,
                strategy: b.strategy,
                priority: b.priority,
            },
            None => usual,
        };
    let safety = &ctx.settings.safety;
    let guard = match ctx.state.board.snakes.len() {
        2 if safety.duel_depth > 0 => duel::safer_move(ctx, decision.dir, safety.duel_depth),
        3 if safety.trio_depth > 0 => group::safer_move(ctx, decision.dir, safety.trio_depth),
        4 if safety.four_depth > 0 => group::safer_move(ctx, decision.dir, safety.four_depth),
        _ => None,
    };
    let guarded = guard.unwrap_or(decision.dir);
    let extended = duel::extend(ctx, guarded);
    let protected = extended.unwrap_or(guarded);
    let tail = duel::tail_escape(ctx, protected);
    let win = if ctx.is_duel() && safety.duel_win_depth > 0 {
        duel::winning_move(ctx, tail.unwrap_or(protected))
    } else {
        None
    };
    if let Some(dir) = win.or(tail).or(extended).or(guard) {
        decision = Decision {
            dir,
            strategy: if win.is_some() {
                "duel_win"
            } else if tail.is_some() {
                "duel_tail"
            } else if extended.is_some() {
                "duel_extend"
            } else if ctx.is_duel() {
                "duel_guard"
            } else {
                "group_guard"
            },
            priority: 0,
        };
        // Утилитам разбора нужна линия даже для хода, которого стратегии
        // не предложили. В живой игре не тратим на это бюджет ответа.
        if explain_guard
            && let Some(played) = play_out(ctx, &Usual, dir, inputs, &opponents, Reply::Forecast)
        {
            outcomes.push(Outcome {
                strategy: decision.strategy,
                first: dir,
                priority: decision.priority,
                died_at: played.died_at,
                score: played.score,
                trace: played.trace,
            });
        }
    }
    (decision, outcomes)
}

fn best_outcome<'a>(outcomes: impl IntoIterator<Item = &'a Outcome>) -> Option<&'a Outcome> {
    // При равенстве — первая по порядку проверки.
    outcomes.into_iter().reduce(|best, candidate| {
        if candidate.score > best.score {
            candidate
        } else {
            best
        }
    })
}

fn defending(ctx: &Context) -> bool {
    let range = ctx.settings.control.duel_defense_range;
    range > 0
        && ctx.is_duel()
        && ctx
            .opponents
            .iter()
            .any(|o| o.length >= ctx.me.length && o.head.manhattan(ctx.me.head) <= range)
        && (ctx.tactics.territory(ctx.me) as f64)
            < ctx.me.length as f64 * ctx.settings.control.duel_defense_ratio
}

/// Поправка к оценке первого шага. Вынужденная еда и выход из кармана важнее.
fn growth_penalty(ctx: &Context, dir: Direction) -> f64 {
    let eat = &ctx.settings.eat;
    if eat.trio_growth_penalty == 0.0
        || ctx.state.board.snakes.len() != 3
        || !ctx.move_info(dir).eats
        || ctx.me.health <= eat.health_margin.saturating_add(1)
    {
        return 0.0;
    }
    let longest = ctx
        .state
        .board
        .snakes
        .iter()
        .filter(|s| s.id != ctx.me.id)
        .map(|s| s.length)
        .max()
        .unwrap_or_default();
    let lead = ctx.me.length.saturating_sub(longest);
    let length_weight = lead.saturating_sub(eat.trio_lead_start) as f64
        / (eat.trio_lead_limit - eat.trio_lead_start) as f64;
    let health_weight = f64::from(ctx.me.health - eat.trio_health_start)
        / f64::from(eat.trio_health_full - eat.trio_health_start);
    eat.trio_growth_penalty * length_weight.min(1.0) * health_weight.clamp(0.0, 1.0)
}

/// Если предложенные стратегии ведут в гибель или победитель заходит из простора в карман,
/// проверяем также направления, которых среди предложений не было.
fn choose_with_escape<'a>(
    ctx: &Context,
    inputs: &Inputs,
    opponents: &Opponents,
    outcomes: &'a mut Vec<Outcome>,
    checked_pressure: bool,
) -> Option<&'a Outcome> {
    let planned = best_outcome(&*outcomes)?;
    if ctx.legal_moves().take(2).count() < 2 || ctx.time_left().is_zero() {
        return best_outcome(&*outcomes);
    }
    let original_count = outcomes.len();
    let all_die = planned.died_at.is_some();
    let planned_dir = planned.first;
    let planned_score = planned.score;
    let margin = if ctx.tactics.territory(ctx.me) >= ctx.me.length {
        worst_exit_margin(ctx, planned_dir)
    } else {
        0
    };
    let penalty = growth_penalty(ctx, planned_dir);
    let bypass = !all_die && margin >= 0 && penalty > 0.0;
    if !all_die && margin >= 0 && !bypass {
        return best_outcome(&*outcomes);
    }

    for m in ctx.legal_moves().filter(|m| m.danger() == Danger::Safe) {
        if outcomes.iter().any(|o| o.first == m.dir) {
            continue;
        }
        let Some(mut played) = play_out(ctx, &Usual, m.dir, inputs, opponents, Reply::Forecast)
        else {
            break;
        };
        if checked_pressure {
            let Some(pressure) = play_out(ctx, &Usual, m.dir, inputs, opponents, Reply::Pressure)
            else {
                break;
            };
            if pressure.score < played.score {
                played = pressure;
            }
        }
        outcomes.push(Outcome {
            strategy: Usual.name(),
            priority: 0,
            first: m.dir,
            died_at: played.died_at,
            score: played.score,
            trace: played.trace,
        });
    }

    if bypass {
        // Не вынуждаем идти в карман или рисковать встречей голов ради отказа от еды.
        let alternative = best_outcome(
            ctx.good_moves()
                .filter(|m| !m.eats)
                .take_while(|_| !ctx.time_left().is_zero())
                .filter(|m| worst_exit_margin(ctx, m.dir) >= 0)
                .filter_map(|m| {
                    best_outcome(
                        outcomes
                            .iter()
                            .filter(|o| o.first == m.dir && o.died_at.is_none()),
                    )
                }),
        );
        // При равенстве сохраняем прежний ход. Даже при полном весе еда
        // может окупиться территорией или выбыванием соперника.
        if let Some(other) = alternative {
            let chosen = if other.score > planned_score - penalty {
                other.first
            } else {
                planned_dir
            };
            // В мониторинге показываем те же баллы, по которым выбран ход.
            for o in outcomes.iter_mut() {
                if o.died_at.is_none() && ctx.move_info(o.first).eats {
                    o.score -= penalty;
                }
            }
            return best_outcome(outcomes.iter().filter(|o| o.first == chosen));
        }
    }
    let fallback = if all_die {
        best_outcome(&*outcomes)
    } else {
        best_outcome(&outcomes[..original_count])
    };
    if margin >= 0 {
        return fallback;
    }

    ctx.good_moves()
        .filter(|m| m.dir != planned_dir)
        .take_while(|_| !ctx.time_left().is_zero())
        .filter_map(|m| {
            let candidate = best_outcome(
                outcomes
                    .iter()
                    .filter(|o| o.first == m.dir && o.died_at.is_none()),
            )?;
            let room = worst_exit_margin(ctx, m.dir);
            // Если обе линии оставляют нас в тесноте, небольшой прирост пространства
            // должен окупить потерю в оценке продолжения.
            let gain = ctx.rollout_settings().territory_weight * (room as f64 - margin as f64);
            (room > margin && (room >= 0 || candidate.score + gain >= planned_score))
                .then_some((room, candidate))
        })
        .max_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.score.total_cmp(&y.score)))
        .map(|(_, candidate)| candidate)
        .or(fallback)
}

/// Сколько клеток остаётся сверх длины при худшем ответе ближайшей к цели головы.
fn worst_exit_margin(ctx: &Context, dir: Direction) -> i64 {
    let target = ctx.move_info(dir).target;
    let rival = ctx
        .state
        .board
        .snakes
        .iter()
        .filter(|s| s.id != ctx.me.id)
        .min_by_key(|s| s.head.manhattan(target));
    ctx.tactics
        .replies(ctx.me, dir, rival)
        .map(|board| {
            let counts = grid::territory(&board);
            tactics::area(&board, &counts, &ctx.me.id).map_or(i64::MIN, |(area, len)| {
                if board.snakes.len() == 1 {
                    i64::MAX
                } else {
                    area as i64 - len as i64
                }
            })
        })
        .min()
        .unwrap_or(i64::MIN)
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
    play_out(ctx, &Usual, first, inputs, &opponents, Reply::Forecast).and_then(|p| p.died_at)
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

#[derive(Clone, Copy)]
enum Reply {
    Forecast,
    Pressure,
    Branch([Option<Direction>; 2], Instant),
}

/// Разыграть стратегию, или `None`, если вышло время.
fn play_out(
    ctx: &Context,
    strategy: &dyn Strategy,
    first: Direction,
    inputs: &Inputs,
    opponents: &Opponents,
    reply: Reply,
) -> Option<Played> {
    let w = ctx.rollout_settings();
    let me = opponents.me;
    let mut gs = ctx.state.clone();
    let mut range = ctx.settings.safety.max_distance;
    if matches!(reply, Reply::Pressure) && defending(ctx) {
        range = range.max(ctx.settings.control.duel_defense_range);
    }
    // Сколько змеек заведомо ниже нас по месту: выбыли раньше нас или вместе с нами, но короче.
    let mut below = 0;
    let mut enemies_left = ctx.opponents.len();
    let mut kills = 0;
    let mut died_at = None;
    let mut trace = Vec::new();
    let deadline = match reply {
        Reply::Branch(_, end) => end.min(ctx.deadline),
        _ => ctx.deadline,
    };
    for step in 1..=w.depth {
        if Instant::now() >= deadline {
            return None;
        }
        let mut moves: Vec<Direction> = gs
            .board
            .snakes
            .iter()
            .map(|s| {
                if s.id != me {
                    if let Reply::Branch(path, _) = reply
                        && let Some(Some(d)) = path.get(step as usize - 1)
                    {
                        return *d;
                    }
                    if ctx.is_duel()
                        && let Some(d) = inputs.predictor.duel_move(&gs, s, ctx.settings, step)
                    {
                        return d;
                    }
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
        if matches!(reply, Reply::Pressure) {
            apply_pressure(&gs.board, &mut moves, opponents, range);
        }
        if Instant::now() >= deadline {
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
        score: score(&gs, ctx, died_at, below, kills),
        trace,
    })
}

/// Ближайший враг выбирает из легальных ответов тот, который оставляет нам меньше места.
/// Разыгрываем этот ответ с теми же ходами остальных змеек, что и при обычном прогнозе.
fn apply_pressure(board: &Board, moves: &mut [Direction], opponents: &Opponents, range: u32) {
    let Some(me) = board.snakes.iter().position(|s| s.id == opponents.me) else {
        return;
    };
    let target = board.snakes[me].head.step(moves[me]);
    let enemies_remain = board
        .snakes
        .iter()
        .any(|s| s.id != opponents.me && !opponents.team.contains(&s.name));
    let rival = board
        .snakes
        .iter()
        .enumerate()
        .filter(|&(i, s)| i != me && (!enemies_remain || !opponents.team.contains(&s.name)))
        .min_by_key(|(_, s)| s.head.manhattan(target));
    let Some((i, rival)) = rival else { return };
    if rival.head.manhattan(target) > range {
        return;
    }

    let grid = grid::Grid::build(board, |_| 0);
    let mut replies = Direction::ALL
        .into_iter()
        .filter(|&d| grid.passable_at(rival.head.step(d), 1));
    let (Some(first), Some(second)) = (replies.next(), replies.next()) else {
        return;
    };
    let forecast = moves[i];
    moves[i] = [first, second]
        .into_iter()
        .chain(replies)
        .min_by_key(|&d| {
            moves[i] = d;
            let mut next = board.clone();
            let eliminated = sim::step(&mut next, moves);
            let area =
                tactics::area(&next, &grid::territory(&next), opponents.me).map(|(cells, _)| cells);
            (
                eliminated.iter().any(|e| e.id == rival.id),
                area,
                d != forecast,
            )
        })
        .unwrap();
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
fn score(gs: &GameState, ctx: &Context, died_at: Option<u32>, below: usize, kills: usize) -> f64 {
    if let Some(step) = died_at {
        return -1e9 + 1e6 * below as f64 + f64::from(step);
    }
    let me = ctx.me.id.as_str();
    let w = ctx.rollout_settings();
    let Some(i) = gs.board.snakes.iter().position(|s| s.id == me) else {
        return -1e9;
    };
    let mine = &gs.board.snakes[i];
    let areas = grid::territory(&gs.board);
    let mut territory = areas[i] as f64;
    let mut length = mine.body.len();
    let mut health = mine.health;
    let mut pressure = 0.0;
    let squeeze = &ctx.settings.squeeze;
    if squeeze.duel_pressure > 0.0
        && ctx.is_duel()
        && gs.board.snakes.len() == 2
        && ctx.me.health >= squeeze.duel_health
        && ctx.me.length.saturating_sub(ctx.longest_opponent())
            >= ctx.settings.eat.length_lead.max(1)
    {
        // При достаточном запасе еда сохраняет ценность, если соперник тоже вырос.
        // Бонус за сжатие территории возможен только при собственном выходе.
        let other = &gs.board.snakes[1 - i];
        let lead = ctx.me.length - ctx.longest_opponent();
        length = length.min(other.length + lead);
        health = health.min(squeeze.duel_health);
        let reserve = other.length as f64 * squeeze.min_territory_ratio;
        if (areas[1 - i] as f64) < reserve
            && territory >= mine.length as f64 * squeeze.min_territory_ratio
            && tactics::has_exit(&gs.board, me)
        {
            pressure = squeeze.duel_pressure * (1.0 - areas[1 - i] as f64 / reserve);
        }
    }
    let (length, health) = growth::effective(ctx, gs, i, territory, length, health);
    // Территория сверх запаса (`territory_cap` × наша длина) ничего не добавляет: розыгрыш
    // должен уводить от ловушек, а не менять цели стратегий. 0 — без ограничения.
    if w.territory_cap > 0.0 {
        let cap_length = if ctx.settings.control.duel_fixed_cap && position::ahead(ctx) {
            ctx.me.length as f64
        } else {
            length
        };
        territory = territory.min(w.territory_cap * cap_length);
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
        + w.length_weight * (length - longest_other as f64)
        + w.health_weight * health
        + w.kill_weight * kills as f64
        + pressure
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predict::library;
    use crate::settings::{RolloutSettings, Settings};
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
    fn tail_exit_against_sentinel_depends_on_the_previous_meal() {
        use Direction::{Down, Left, Right, Up};

        // Arena 51ffebc7, ход 166. Еда на (10,3) задерживает хвост на (9,3).
        #[rustfmt::skip]
        let start = state(11, 11, snake("me", &[
            (10,2),(10,1),(10,0),(9,0),(8,0),(8,1),(9,1),(9,2),(9,3),(9,4),
        ],71), vec![
            snake("LostNeurons", &[
                (2,0),(3,0),(4,0),(5,0),(6,0),(6,1),(6,2),(7,2),
                (7,3),(7,4),(7,5),(7,6),(7,7),(6,7),(6,6),
            ],97),
            snake("Sentinel", &[
                (9,5),(9,6),(9,7),(9,8),(9,9),(8,9),(7,9),(7,10),(6,10),(5,10),(4,10),
                (3,10),(3,9),(3,8),(2,8),(1,8),(0,8),(0,7),(0,6),(0,5),(0,4),
            ],93),
            snake("RootCode", &[(4,4),(4,3),(4,2),(3,2),(3,3),(2,3),(1,3),(0,3)],99),
        ], &[(5,9)]);
        let settings: Settings = toml::from_str(include_str!("../settings.toml")).unwrap();
        let inputs = Inputs {
            strategies: &strategy::registry(),
            models: &library(),
            predictor: &Predictor::default(),
            team: &Team::default(),
        };
        for (ate, expected) in [(true, Up), (false, Left)] {
            let mut gs = start.clone();
            if ate {
                gs.board.food.push(Coord::new(10, 3));
            }
            assert!(sim::step(&mut gs.board, &[Up, Left, Right, Left]).is_empty());
            gs.you = gs.board.snakes[0].clone();
            gs.turn = 167;
            let ctx = Context::build(&gs, Instant::now(), inputs.team, None, &settings);
            assert_eq!(ctx.move_info(Left).legal, !ate);
            assert_eq!(decide_move(&ctx, &inputs).dir, expected);
            let deaths = sim::step(&mut gs.board, &[Left, Up, Down, Left]);
            assert_eq!(
                deaths.iter().find(|e| e.id == gs.you.id).map(|e| e.cause),
                ate.then_some(sim::Cause::SelfCollision)
            );
        }
    }

    #[test]
    fn defense_checks_a_longer_rival_even_if_all_strategies_agree() {
        // d462be2c, ход 246. Уход к еде вправо оставляет нам открытый коридор.
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (0, 2),
                    (1, 2),
                    (2, 2),
                    (2, 3),
                    (3, 3),
                    (3, 2),
                    (3, 1),
                    (4, 1),
                    (4, 0),
                    (5, 0),
                    (5, 1),
                    (6, 1),
                    (6, 2),
                    (6, 3),
                    (6, 4),
                    (6, 5),
                    (5, 5),
                    (5, 5),
                ],
                100,
            ),
            vec![snake(
                "op",
                &[
                    (3, 5),
                    (3, 6),
                    (4, 6),
                    (4, 7),
                    (5, 7),
                    (5, 6),
                    (6, 6),
                    (6, 7),
                    (6, 8),
                    (6, 9),
                    (5, 9),
                    (5, 8),
                    (4, 8),
                    (3, 8),
                    (3, 7),
                    (2, 7),
                    (1, 7),
                    (1, 6),
                    (1, 5),
                    (1, 4),
                    (2, 4),
                ],
                79,
            )],
            &[(7, 10), (7, 0)],
        );
        let mut settings = Settings::default();
        let team = Team::default();
        assert!(!defending(&Context::build(
            &gs,
            Instant::now(),
            &team,
            None,
            &settings
        )));
        settings.control.duel_defense_range = 6;
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert!(defending(&ctx));
        let models = library();
        let opponents = Opponents {
            models: &models,
            chosen: &[],
            me: &gs.you.id,
            team: &team,
            team_game: false,
            settings: &settings,
        };
        let mut moves = [Direction::Up, Direction::Right];
        apply_pressure(
            &gs.board,
            &mut moves,
            &opponents,
            settings.control.duel_defense_range,
        );
        assert_eq!(moves[1], Direction::Down);
    }

    #[test]
    fn growth_penalty_scales_with_both_lead_and_health() {
        let mut settings = Settings::default();
        settings.eat.trio_growth_penalty = 8.0;
        let team = Team::default();
        let penalty = |lead: usize, health, rivals| {
            let gs = state(
                11,
                11,
                snake("me", &[(3, 5); 10], health),
                vec![
                    snake("a", &vec![(8, 8); 10 - lead], 90),
                    snake("b", &[(1, 1); 3], 90),
                    snake("c", &[(8, 1); 3], 90),
                ]
                .into_iter()
                .take(rivals)
                .collect(),
                &[(4, 5)],
            );
            let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
            assert_eq!(growth_penalty(&ctx, Direction::Up), 0.0);
            growth_penalty(&ctx, Direction::Right)
        };
        assert_eq!(penalty(2, 100, 2), 0.0);
        assert_eq!(penalty(4, 60, 2), 2.0);
        assert_eq!(penalty(6, 40, 2), 0.0);
        assert_eq!(penalty(7, 100, 2), 8.0);
        assert_eq!(penalty(7, 100, 1), 0.0);
        assert_eq!(penalty(7, 100, 3), 0.0);
    }

    #[test]
    fn trio_weighs_surplus_food_but_keeps_emergency_food() {
        // 32bb2d21, ход 213. Слева еда, снизу открытый выход.
        let mut gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (5, 10),
                    (6, 10),
                    (7, 10),
                    (7, 9),
                    (8, 9),
                    (8, 8),
                    (8, 7),
                    (8, 6),
                    (9, 6),
                    (10, 6),
                    (10, 5),
                    (10, 4),
                    (10, 3),
                    (9, 3),
                    (9, 4),
                    (9, 5),
                    (8, 5),
                    (8, 4),
                    (7, 4),
                    (7, 5),
                ],
                97,
            ),
            vec![
                snake(
                    "a",
                    &[(3, 2), (4, 2), (5, 2), (5, 1), (6, 1), (6, 0), (7, 0)],
                    96,
                ),
                snake(
                    "b",
                    &[
                        (8, 3),
                        (7, 3),
                        (6, 3),
                        (6, 4),
                        (6, 5),
                        (6, 6),
                        (5, 6),
                        (5, 5),
                        (5, 4),
                        (5, 3),
                        (4, 3),
                        (3, 3),
                    ],
                    88,
                ),
            ],
            &[(1, 1), (10, 1), (10, 0), (4, 10), (5, 0), (8, 0), (3, 8)],
        );
        let mut settings = Settings::default();
        settings.rollout.enabled = true;
        let team = Team::default();
        let strategies = strategy::select(Some("eat,hunt,squeeze,escape,survive")).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let play = |gs: &GameState, settings: &Settings| {
            let ctx = Context::build(gs, Instant::now(), &team, None, settings);
            decide(&ctx, &inputs(&strategies, &models, &predictor, &team))
                .0
                .dir
        };
        assert_eq!(play(&gs, &settings), Direction::Left);
        settings.eat.trio_growth_penalty = 0.1;
        assert_eq!(play(&gs, &settings), Direction::Left);
        settings.eat.trio_growth_penalty = 8.0;
        assert_eq!(play(&gs, &settings), Direction::Down);
        gs.you.health = 1;
        gs.board.snakes[0].health = 1;
        assert_eq!(play(&gs, &settings), Direction::Left);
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

        settings.rollout_by_opponents.one = Some(crate::settings::RolloutOverrides {
            enabled: Some(false),
            ..Default::default()
        });
        let ctx = Context::build(&gs, Instant::now(), &team, None, &settings);
        assert_eq!(
            decide_move(&ctx, &inputs(&strategies, &models, &predictor, &team)),
            usual
        );
    }

    #[test]
    fn attack_rollout_takes_the_other_route_when_the_rival_can_cut_it_off() {
        // 3c5090be, ход 315. При ходе вправо погоня рассчитывала на уход UwuTek вверх.
        // Поворот соперника вниз и вправо отрезает нас от свободной части поля.
        let gs = state(
            11,
            11,
            snake(
                "me",
                &[
                    (2, 3),
                    (1, 3),
                    (0, 3),
                    (0, 4),
                    (0, 5),
                    (0, 6),
                    (1, 6),
                    (2, 6),
                    (2, 7),
                    (2, 8),
                    (3, 8),
                    (3, 9),
                    (3, 10),
                    (4, 10),
                    (5, 10),
                    (6, 10),
                    (7, 10),
                    (7, 9),
                    (8, 9),
                    (9, 9),
                    (9, 10),
                    (10, 10),
                    (10, 9),
                    (10, 8),
                    (9, 8),
                    (8, 8),
                    (7, 8),
                    (6, 8),
                    (6, 9),
                    (5, 9),
                ],
                81,
            ),
            vec![snake(
                "op",
                &[
                    (5, 6),
                    (5, 7),
                    (4, 7),
                    (3, 7),
                    (3, 6),
                    (4, 6),
                    (4, 5),
                    (3, 5),
                    (2, 5),
                    (1, 5),
                    (1, 4),
                    (2, 4),
                    (3, 4),
                    (4, 4),
                    (5, 4),
                    (6, 4),
                ],
                43,
            )],
            &[(6, 3), (10, 5), (5, 2), (5, 5), (7, 1), (7, 3), (0, 1)],
        );
        let ctx = Context::new(&gs, Instant::now());
        let strategies = strategy::select(None).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::default();
        let inputs = inputs(&strategies, &models, &predictor, &team);

        assert_eq!(brain::decide(&ctx, &strategies).dir, Direction::Right);
        let (decision, outcomes) = decide(&ctx, &inputs);
        assert_eq!(decision.dir, Direction::Down, "{outcomes:?}");
    }

    #[test]
    fn lynx_can_dodge_the_head_win_predicted_by_the_food_plan() {
        use Direction::{Down, Up};

        // Arena 43b664c0, ход 246. В модели eat встреча голов на десятом шаге.
        #[rustfmt::skip]
        let mut gs = state(11, 11, snake("me", &[
            (7,5),(6,5),(6,4),(5,4),(5,5),(5,6),(5,7),(4,7),(4,8),(4,9),(4,10),(3,10),
            (3,9),(3,8),(3,7),(3,6),(3,5),(3,4),(3,3),(2,3),(1,3),(0,3),(0,4),(0,4),
        ],100), vec![snake("Lynx", &[
            (8,2),(7,2),(6,2),(5,2),(5,1),(5,0),(4,0),(3,0),(2,0),(1,0),
            (1,1),(0,1),(0,2),(1,2),(2,2),(3,2),(3,1),(4,1),(4,2),(4,3),
        ],93)], &[(10,2),(8,3),(8,9),(9,2)]);
        gs.turn = 246;
        gs.game.timeout = 5000;
        let models: Vec<_> = library().into_iter().filter(|m| m.name == "eat").collect();
        let strategies = strategy::registry();
        let predictor = Predictor::default();
        let team = Team::default();
        let inputs = inputs(&strategies, &models, &predictor, &team);
        let mut cfg: Settings = toml::from_str(include_str!("../settings.toml")).unwrap();
        // В этой партии проверяем именно прогноз eat до и после ответного прижима.
        cfg.predict.duel_model_depth = 0;
        cfg.control.duel_check_head_win = false;
        cfg.control.duel_space_weight = 24.0;
        cfg.control.duel_food_weight = 4.0;
        cfg.control.duel_hold_depth = 1;
        cfg.control.duel_hold_budget_ms = 500;
        let choose = |cfg: &Settings| {
            let ctx = Context::build(&gs, Instant::now(), &team, None, cfg);
            decide(&ctx, &inputs)
        };
        let (original, plans) = choose(&cfg);
        assert_eq!((original.strategy, original.dir), ("eat", Up));
        let eat = plans.iter().find(|p| p.strategy == "eat").unwrap();
        assert!(eat.predicts_head_win());
        assert_eq!(eat.trace.len(), 10);

        cfg.control.duel_check_head_win = true;
        let (checked, plans) = choose(&cfg);
        assert_eq!((checked.strategy, checked.dir), ("squeeze", Down));
        assert!(
            !plans
                .iter()
                .find(|p| p.strategy == "eat")
                .unwrap()
                .predicts_head_win()
        );
    }

    #[test]
    fn pressure_tests_a_dodge_instead_of_assuming_a_losing_head_collision() {
        let gs = state(
            7,
            7,
            snake("me", &[(2, 2), (1, 2), (1, 1), (0, 1)], 90),
            vec![snake("mate", &[(3, 3), (3, 4), (3, 5)], 90)],
            &[],
        );
        let models = library();
        let team = Team::new(["mate"]);
        let settings = Settings::default();
        let opponents = Opponents {
            models: &models,
            chosen: &[],
            me: &gs.you.id,
            team: &team,
            team_game: true,
            settings: &settings,
        };
        let mut moves = [Direction::Right, Direction::Down];
        let mut forecast = gs.board.clone();
        assert_eq!(
            sim::step(&mut forecast, &moves)[0].cause,
            sim::Cause::HeadCollision
        );

        apply_pressure(
            &gs.board,
            &mut moves,
            &opponents,
            settings.safety.max_distance,
        );
        let mut dodge = gs.board.clone();
        assert!(sim::step(&mut dodge, &moves).is_empty());

        let mut board = gs.board.clone();
        board
            .snakes
            .push(snake("enemy", &[(6, 6), (6, 5), (6, 4)], 90));
        let forecast = [Direction::Right, Direction::Down, Direction::Left];
        let mut moves = forecast;
        apply_pressure(&board, &mut moves, &opponents, settings.safety.max_distance);
        assert_eq!(
            moves, forecast,
            "враги ещё на поле, мир с напарником действует"
        );
    }

    #[test]
    fn tries_an_unproposed_exit_when_every_strategy_leads_into_the_gap() {
        // e0615c6b, ход 184. Справа коридор между телами strixcore и elizabeth4.
        #[rustfmt::skip]
        let gs = state(
            11, 11,
            snake("me", &[
                (2, 6), (2, 5), (1, 5), (1, 4), (1, 3), (2, 3), (2, 2), (2, 1),
                (2, 0), (3, 0), (4, 0),
            ], 91),
            vec![
                snake("strixcore", &[
                    (5, 1), (5, 2), (4, 2), (4, 3), (3, 3), (3, 4), (3, 5), (4, 5),
                    (5, 5), (6, 5), (7, 5), (7, 4),
                ], 65),
                snake("elizabeth4", &[
                    (8, 6), (7, 6), (7, 7), (6, 7), (5, 7), (4, 7), (3, 7), (3, 8),
                    (4, 8), (5, 8), (6, 8), (7, 8), (7, 9), (7, 10),
                ], 93),
            ],
            &[(8, 8), (6, 9)],
        );
        let ctx = Context::new(&gs, Instant::now());
        let strategies = strategy::select(None).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::default();
        let inputs = inputs(&strategies, &models, &predictor, &team);

        assert_eq!(brain::decide(&ctx, &strategies).dir, Direction::Right);
        let (decision, outcomes) = decide(&ctx, &inputs);
        assert!(
            outcomes
                .iter()
                .take(strategies.len())
                .all(|o| o.first == Direction::Right)
        );
        assert_eq!(decision.dir, Direction::Up, "{outcomes:?}");
        assert_eq!(decision.strategy, Usual.name());
    }

    #[test]
    fn preserves_an_exit_when_food_scores_higher_at_the_end_of_the_rollout() {
        // 7f0e32c1, ход 390. Вниз можно взять еду, но уже первый шаг отрезает выход.
        #[rustfmt::skip]
        let gs = state(
            11, 11,
            snake("me", &[
                (8, 4), (7, 4), (7, 3), (7, 2), (6, 2), (6, 1), (6, 0), (5, 0),
                (5, 1), (4, 1), (4, 0), (3, 0), (3, 1), (3, 2), (3, 3), (3, 4),
                (3, 5), (3, 6), (3, 7), (4, 7), (4, 6), (5, 6), (5, 5), (4, 5),
                (4, 4), (4, 3), (4, 2), (5, 2), (5, 3), (6, 3), (6, 4), (6, 5),
                (6, 6), (7, 6), (7, 6),
            ], 100),
            vec![snake("op", &[
                (8, 8), (9, 8), (9, 7), (10, 7), (10, 8), (10, 9), (10, 10), (9, 10),
                (9, 9), (8, 9), (8, 10), (7, 10), (6, 10), (5, 10), (4, 10), (3, 10),
                (3, 9), (2, 9), (2, 10), (1, 10), (0, 10), (0, 9), (0, 8), (0, 7),
                (0, 6), (1, 6), (1, 6),
            ], 100)],
            &[(0, 1), (9, 0), (10, 2), (10, 4), (9, 6), (8, 2), (7, 8)],
        );
        let ctx = Context::new(&gs, Instant::now());
        let strategies = strategy::select(None).unwrap();
        let models = library();
        let predictor = Predictor::default();
        let team = Team::default();
        let inputs = inputs(&strategies, &models, &predictor, &team);
        let opponents = Opponents {
            models: &models,
            chosen: &[],
            me: &gs.you.id,
            team: &team,
            team_game: false,
            settings: ctx.settings,
        };
        let mut outcomes = vec![
            Outcome {
                strategy: "eat",
                priority: 50,
                first: Direction::Down,
                died_at: None,
                score: 84.0,
                trace: Vec::new(),
            },
            Outcome {
                strategy: "survive",
                priority: 10,
                first: Direction::Up,
                died_at: None,
                score: 79.8,
                trace: Vec::new(),
            },
        ];

        assert!(worst_exit_margin(&ctx, Direction::Down) < 0);
        assert!(worst_exit_margin(&ctx, Direction::Up) > 0);
        let chosen = choose_with_escape(&ctx, &inputs, &opponents, &mut outcomes, false).unwrap();
        assert_eq!(chosen.first, Direction::Up);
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
        let (decision, outcomes) =
            decide_live(&ctx, &inputs(&strategies, &models, &predictor, &team));
        assert!(outcomes.is_empty());
        assert_eq!(decision, brain::decide(&ctx, &strategies));
    }

    #[test]
    fn duel_pressure_discounts_only_surplus_growth_with_a_healthy_lead() {
        let mut settings = Settings::default();
        settings.squeeze.duel_pressure = 6.0;
        let mut gs = state(
            11,
            11,
            snake("me", &[(3, 5), (3, 4), (3, 3), (3, 2), (3, 1)], 85),
            vec![snake("op", &[(8, 5), (8, 4), (8, 3)], 85)],
            &[],
        );
        let growth = |gs: &GameState, settings: &Settings| {
            let ctx = Context::build(gs, Instant::now(), &Team::default(), None, settings);
            let mut fed = gs.clone();
            let me = &mut fed.board.snakes[0];
            me.health = 100;
            me.length += 1;
            me.body.push(*me.body.last().unwrap());
            score(&fed, &ctx, None, 0, 0) - score(gs, &ctx, None, 0, 0)
        };
        assert!(growth(&gs, Settings::defaults()) > 0.0);
        assert_eq!(growth(&gs, &settings), 0.0);
        gs.you.health = 30;
        gs.board.snakes[0].health = 30;
        assert!(growth(&gs, &settings) > 0.0);
        gs.you.health = 85;
        gs.board.snakes[0].health = 85;
        gs.board
            .snakes
            .push(snake("third", &[(9, 9), (9, 8), (9, 7)], 85));
        assert!(growth(&gs, &settings) > 0.0);
        gs.board.snakes.pop();
        gs.board.snakes[1] = snake("op", &[(8, 5), (8, 4), (8, 3), (8, 2)], 85);
        assert!(growth(&gs, &settings) > 0.0);
    }

    #[test]
    fn duel_pressure_rewards_confinement_only_with_our_own_exit() {
        let mut settings = Settings::default();
        settings.squeeze.duel_pressure = 6.0;
        let bonus = |gs: &GameState| {
            let mut no_bonus = settings.clone();
            no_bonus.squeeze.duel_pressure = 0.0;
            let evaluate = |cfg: &Settings| {
                let ctx = Context::build(gs, Instant::now(), &Team::default(), None, cfg);
                score(gs, &ctx, None, 0, 0)
            };
            evaluate(&settings) - evaluate(&no_bonus)
        };
        let mut gs = state(
            7,
            7,
            snake("me", &[(1, 1), (2, 1), (2, 0), (3, 0), (4, 0)], 60),
            vec![snake("op", &[(0, 0), (0, 1), (0, 2)], 60)],
            &[],
        );
        assert!(bonus(&gs) > 0.0);
        gs.board.snakes[0] = snake("me", &[(6, 6), (6, 5), (5, 5), (5, 6), (4, 6)], 60);
        gs.you = gs.board.snakes[0].clone();
        assert_eq!(bonus(&gs), 0.0);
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
        let mut settings = Settings {
            rollout: RolloutSettings {
                territory_weight: 1.0,
                length_weight: 0.0,
                health_weight: 0.0,
                territory_cap: 0.0,
                ..RolloutSettings::default()
            },
            ..Settings::default()
        };
        let evaluate = |settings: &Settings| {
            let ctx = Context::build(&gs, Instant::now(), &Team::default(), None, settings);
            score(&gs, &ctx, None, 0, 0)
        };
        assert_eq!(evaluate(&settings), 48.0);
        settings.rollout.territory_cap = 2.0;
        assert_eq!(evaluate(&settings), 6.0, "не больше 2 × длина");
    }

    #[test]
    fn death_is_worse_than_any_position_and_later_death_is_better() {
        let gs = state(7, 7, snake("me", &[(3, 3), (3, 2), (3, 1)], 1), vec![], &[]);
        let ctx = Context::new(&gs, Instant::now());
        let alive = score(&gs, &ctx, None, 0, 0);
        let early = score(&gs, &ctx, Some(1), 0, 0);
        let late = score(&gs, &ctx, Some(4), 0, 0);
        let higher_place = score(&gs, &ctx, Some(1), 1, 0);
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
