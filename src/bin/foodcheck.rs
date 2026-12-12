//! Почему наша змейка не идёт к еде: разбор по записанным играм.
//!
//!   cargo run --release --bin foodcheck -- <игры.jsonl>
//!
//! Файл игры — состояния глазами нашей змейки (`record.games_dir` или
//! `scripts/analysis/details_to_states.py`). Утилита заново проигрывает решения бота с текущими
//! настройками и на каждом ходу, где есть «лёгкая» еда — наша (дойдём первыми, как считает `eat`)
//! и не дальше `EASY` ходов, — смотрит, приблизились ли мы к ней, а если нет — почему:
//! `eat` не нужна, `eat` не нашла хода, важнее другая стратегия или розыгрыш выбрал другую.

use std::collections::BTreeMap;
use std::time::Instant;

use snake_battle::api::{Coord, GameState};
use snake_battle::brain;
use snake_battle::context::Context;
use snake_battle::geometry::Direction;
use snake_battle::grid::UNREACHABLE;
use snake_battle::predict::{self, Predictor};
use snake_battle::rollout;
use snake_battle::settings;
use snake_battle::strategy;
use snake_battle::team::Team;

/// Еда «лёгкая», если до неё не больше стольких ходов.
const EASY: u16 = 3;

#[derive(Default)]
struct Tally {
    turns: usize,
    replay_matched: usize,
    replay_checked: usize,
    eaten: usize,
    easy_turns: usize,
    easy_approached: usize,
    /// Почему не пошли к лёгкой еде → сколько раз.
    reasons: BTreeMap<String, usize>,
    /// Наше превосходство в длине, когда `eat` не нужна, а лёгкая еда рядом.
    lead_when_not_needed: Vec<i64>,
    /// Кто выбрал ход: обычный выбор и после розыгрыша.
    usual_by: BTreeMap<&'static str, usize>,
    final_by: BTreeMap<&'static str, usize>,
    /// Обычный выбор — `eat`, а розыгрыш выбрал другую: гибнет ли `eat` в розыгрыше.
    eat_overridden: usize,
    eat_overridden_eat_dies: usize,
    eat_overridden_gap: Vec<f64>,
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("использование: foodcheck <игра.jsonl>...");
        std::process::exit(2);
    }
    let (settings, _) = settings::load_from_env().unwrap_or_else(|e| {
        eprintln!("ошибка: {e}");
        std::process::exit(2);
    });
    let strategies = strategy::select(Some(&settings.strategies.enabled.join(",")))
        .expect("стратегии проверены настройками");
    let eat = strategies.iter().find(|s| s.name() == "eat");
    let team = Team::new(settings.team.names.iter().map(String::as_str));
    let models = predict::library();
    let mut t = Tally::default();

    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let states: Vec<GameState> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let Some(last) = states.last() else { continue };
        let me = last.you.id.clone();
        let mut predictor = Predictor::default();
        for (i, gs) in states.iter().enumerate() {
            if !gs.board.snakes.iter().any(|s| s.id == me) {
                continue;
            }
            predictor.observe(gs, &models, Some(&me), &team, &settings);
            let forecasts = predictor.forecasts(&settings.predict);
            let ctx = Context::build(gs, Instant::now(), &team, Some(&forecasts), &settings);
            let usual = brain::decide(&ctx, &strategies);
            let inputs = rollout::Inputs {
                strategies: &strategies,
                models: &models,
                predictor: &predictor,
                team: &team,
            };
            let (decision, outcomes) = if ctx.rollout_settings().enabled {
                rollout::decide(&ctx, &inputs)
            } else {
                (usual.clone(), Vec::new())
            };
            t.turns += 1;
            *t.usual_by.entry(usual.strategy).or_default() += 1;
            *t.final_by.entry(decision.strategy).or_default() += 1;

            // Что было на самом деле: ход по сдвигу головы и съели ли еду.
            if let Some(next) = states.get(i + 1) {
                let actual = step_between(gs.you.head, next.you.head);
                if let Some(a) = actual {
                    t.replay_checked += 1;
                    t.replay_matched += usize::from(a == decision.dir);
                }
                if next.you.length > gs.you.length {
                    t.eaten += 1;
                }
            }

            if usual.strategy == "eat" && decision.strategy != "eat" {
                t.eat_overridden += 1;
                let eat_o = outcomes.iter().find(|o| o.strategy == "eat");
                let chosen = outcomes
                    .iter()
                    .find(|o| o.strategy == decision.strategy && o.first == decision.dir);
                if let (Some(e), Some(c)) = (eat_o, chosen) {
                    if e.died_at.is_some() {
                        t.eat_overridden_eat_dies += 1;
                    } else {
                        t.eat_overridden_gap.push(c.score - e.score);
                    }
                }
            }

            // Ближайшая «наша» еда: дойдём строго раньше соперников или одновременно, но длиннее.
            let easy = gs
                .board
                .food
                .iter()
                .filter_map(|&f| {
                    let idx = ctx.grid.index(f)?;
                    let mine = ctx.my_dist[idx];
                    let ours = mine != UNREACHABLE
                        && ctx.opponents.iter().zip(&ctx.opp_dist).all(|(o, d)| {
                            d[idx] > mine || (d[idx] == mine && o.length < ctx.me.length)
                        });
                    (ours && mine <= EASY).then_some((mine, f))
                })
                .min_by_key(|&(d, _)| d);
            let Some((dist, food)) = easy else { continue };
            t.easy_turns += 1;
            if approaches(&ctx, decision.dir, food, dist) {
                t.easy_approached += 1;
                continue;
            }
            let reason = match eat {
                None => "eat выключена".to_string(),
                Some(eat) => match (eat.check(&ctx), eat.play(&ctx)) {
                    (None, _) => {
                        let longest = ctx.opponents.iter().map(|o| o.length).max().unwrap_or(0);
                        t.lead_when_not_needed
                            .push(ctx.me.length as i64 - longest as i64);
                        "eat не нужна: мы достаточно длинные и не голодны".to_string()
                    }
                    (Some(_), None) => "eat не нашла хорошего хода к своей еде".to_string(),
                    (Some(_), Some(_)) if usual.strategy != "eat" => {
                        format!("по приоритету важнее {}", usual.strategy)
                    }
                    (Some(_), Some(_)) if decision.strategy != "eat" => {
                        format!("розыгрыш выбрал {} вместо eat", decision.strategy)
                    }
                    _ => "eat пошла к другой еде".to_string(),
                },
            };
            *t.reasons.entry(reason).or_default() += 1;
        }
    }

    let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
    println!(
        "Игр: {}, наших ходов: {}. Повтор совпал с ходами в игре: {} из {} ({:.1} %)",
        files.len(),
        t.turns,
        t.replay_matched,
        t.replay_checked,
        pct(t.replay_matched, t.replay_checked)
    );
    println!(
        "Съели еды: {} — {:.1} на 100 ходов",
        t.eaten,
        pct(t.eaten, t.turns)
    );
    let shares = |m: &BTreeMap<&'static str, usize>| {
        m.iter()
            .map(|(k, v)| format!("{k} {:.0} %", pct(*v, t.turns)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("Кто выбрал бы ход по приоритету: {}", shares(&t.usual_by));
    println!("Кто выбрал ход после розыгрыша:  {}", shares(&t.final_by));
    println!(
        "По приоритету шла бы к еде (eat), а розыгрыш выбрал другую: {} ходов ({:.0} % ходов eat). \
         Из них eat в розыгрыше гибнет: {}, жива, но с худшей оценкой: {} (медиана разницы {:.1})",
        t.eat_overridden,
        pct(t.eat_overridden, *t.usual_by.get("eat").unwrap_or(&0)),
        t.eat_overridden_eat_dies,
        t.eat_overridden_gap.len(),
        median(&mut t.eat_overridden_gap)
    );
    println!(
        "\nХодов с лёгкой едой (наша, не дальше {EASY} ходов): {} ({:.0} % ходов). Приблизились к ней: {} ({:.0} %)",
        t.easy_turns,
        pct(t.easy_turns, t.turns),
        t.easy_approached,
        pct(t.easy_approached, t.easy_turns)
    );
    let missed = t.easy_turns - t.easy_approached;
    println!("Не пошли к лёгкой еде: {missed}. Почему:");
    let mut reasons: Vec<_> = t.reasons.iter().collect();
    reasons.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    for (why, n) in reasons {
        println!("  {n:>5} ({:>3.0} %) — {why}", pct(*n, missed));
    }
    if !t.lead_when_not_needed.is_empty() {
        let mut lead = t.lead_when_not_needed.clone();
        lead.sort_unstable();
        println!(
            "  Когда eat не нужна, мы длиннее самой длинной соперницы на: медиана {}, от {} до {}",
            lead[lead.len() / 2],
            lead[0],
            lead[lead.len() - 1]
        );
    }
}

/// Приближает ли ход `dir` к клетке `food`, до которой сейчас `dist` ходов.
fn approaches(ctx: &Context, dir: Direction, food: Coord, dist: u16) -> bool {
    let m = ctx.move_info(dir);
    m.legal && m.distance_to(&ctx.grid, food) < dist
}

fn step_between(from: Coord, to: Coord) -> Option<Direction> {
    Direction::ALL.into_iter().find(|&d| from.step(d) == to)
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}
