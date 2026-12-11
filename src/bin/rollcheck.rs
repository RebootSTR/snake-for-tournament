//! Проверка розыгрыша стратегий (`SPEC.md`, 3.4) на записанных играх, без изменения бота.
//!
//!   cargo run --release --bin rollcheck -- games/arena/*.jsonl
//!
//! Файл игры — запись сервера (`record.games_dir`), `you` — наша змейка. Утилита заново
//! проигрывает игру: прогноз учится на ходах соперников, а на каждом ходу мы разыгрываем все
//! наши стратегии (`rollout::decide`, настройки из `settings.toml`, `rollout.enabled` не важен).
//! В записи бот играл без розыгрыша, поэтому смотрим:
//! - видел ли розыгрыш обычной стратегии нашу гибель заранее и за сколько ходов;
//! - был ли тогда у другой стратегии розыгрыш без гибели (выход);
//! - как часто предсказанная гибель случилась на самом деле;
//! - как часто розыгрыш поменял бы ход и сколько он стоит по времени.

use std::time::Instant;

use snake_battle::api::GameState;
use snake_battle::brain;
use snake_battle::context::Context;
use snake_battle::predict::{self, Predictor};
use snake_battle::rollout;
use snake_battle::settings;
use snake_battle::strategy;
use snake_battle::team::Team;

/// Что показал розыгрыш на одном ходу.
struct Turn {
    turn: u32,
    /// Розыгрыш поменял бы ход.
    changed: bool,
    /// На каком ходу розыгрыша погибли при обычной стратегии.
    usual_dies: Option<u32>,
    /// Розыгрыш выбрал стратегию без гибели.
    escape: bool,
    /// Обычная стратегия гибнет, но какой-то из 4 первых ходов с обычным продолжением — нет
    /// (отложенная идея, `SPEC.md`, раздел 6).
    escape_by_first_move: bool,
    micros: u128,
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("использование: rollcheck <игра.jsonl>...");
        std::process::exit(2);
    }
    let (settings, _) = settings::load_from_env().unwrap_or_else(|e| {
        eprintln!("ошибка: {e}");
        std::process::exit(2);
    });
    let strategies = strategy::select(Some(&settings.strategies.enabled.join(",")))
        .expect("стратегии проверены настройками");
    let team = Team::new(settings.team.names.iter().map(String::as_str));
    let models = predict::library();
    let depth = settings.rollout.depth;

    let mut all: Vec<Turn> = Vec::new();
    let mut deaths = 0;
    // За сколько ходов до гибели розыгрыш обычной стратегии впервые и непрерывно видел гибель.
    let mut seen_ahead: Vec<u32> = Vec::new();
    let mut deaths_with_escape = 0;
    let mut deaths_with_first_move_escape = 0;
    // Предсказания гибели: сколько всего и сколько сбылось в пределах предсказанного хода.
    let (mut predicted, mut came_true) = (0u64, 0u64);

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
        let died = !last.board.snakes.iter().any(|s| s.id == me);

        let mut predictor = Predictor::default();
        let mut turns: Vec<Turn> = Vec::new();
        for gs in states
            .iter()
            .filter(|g| g.board.snakes.iter().any(|s| s.id == me))
        {
            predictor.observe(gs, &models, Some(&me), &team, &settings);
            let forecasts = predictor.forecasts(&settings.predict);
            // Время на ход не ограничиваем: здесь важно, что покажет розыгрыш до конца.
            let mut ctx = Context::build(gs, Instant::now(), &team, Some(&forecasts), &settings);
            ctx.deadline = Instant::now() + std::time::Duration::from_secs(60);
            let usual = brain::decide(&ctx, &strategies);
            let inputs = rollout::Inputs {
                strategies: &strategies,
                models: &models,
                predictor: &predictor,
                team: &team,
            };
            let started = Instant::now();
            let (decision, outcomes) = rollout::decide(&ctx, &inputs);
            let micros = started.elapsed().as_micros();
            let usual_dies = outcomes
                .iter()
                .find(|o| o.strategy == usual.strategy)
                .and_then(|o| o.died_at);
            let chosen_dies = outcomes
                .iter()
                .find(|o| o.strategy == decision.strategy && o.first == decision.dir)
                .and_then(|o| o.died_at);
            let escape_by_first_move = usual_dies.is_some()
                && ctx
                    .legal_moves()
                    .any(|m| rollout::died_after_first(&ctx, &inputs, m.dir).is_none());
            turns.push(Turn {
                turn: gs.turn,
                changed: decision.dir != usual.dir,
                usual_dies,
                escape: usual_dies.is_some() && chosen_dies.is_none(),
                escape_by_first_move,
                micros,
            });
        }

        // Последний ход, на котором мы были живы; гибель — на следующем.
        let death_turn = died.then(|| turns.last().map_or(0, |t| t.turn + 1));
        if let Some(dt) = death_turn {
            deaths += 1;
            let mut ahead = 0;
            for t in turns.iter().rev() {
                if t.usual_dies.is_some() && dt - t.turn <= depth {
                    ahead = dt - t.turn;
                } else {
                    break;
                }
            }
            seen_ahead.push(ahead);
            let window = turns.iter().filter(|t| dt - t.turn <= depth);
            let window: Vec<&Turn> = window.collect();
            if window.iter().any(|t| t.escape) {
                deaths_with_escape += 1;
            }
            if window.iter().any(|t| t.escape || t.escape_by_first_move) {
                deaths_with_first_move_escape += 1;
            }
        }
        for t in &turns {
            if let Some(k) = t.usual_dies {
                predicted += 1;
                if death_turn.is_some_and(|dt| dt - t.turn <= k) {
                    came_true += 1;
                }
            }
        }
        all.extend(turns);
    }

    let n = all.len().max(1);
    let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
    println!(
        "Игр: {}, ходов: {}, гибелей: {deaths}. Глубина розыгрыша: {depth}",
        files.len(),
        all.len()
    );
    let changed = all.iter().filter(|t| t.changed).count();
    println!(
        "Розыгрыш поменял бы ход: {changed} из {} ({:.1} %)",
        all.len(),
        pct(changed, n)
    );
    seen_ahead.sort_unstable();
    let seen = seen_ahead.iter().filter(|&&a| a > 0).count();
    let early = seen_ahead.iter().filter(|&&a| a >= 3).count();
    println!(
        "Гибель видна заранее (розыгрыш обычной стратегии предсказал её и не переставал): \
         в {seen} из {deaths}, за 3+ хода — в {early}, медиана {} хода",
        seen_ahead.get(seen_ahead.len() / 2).copied().unwrap_or(0)
    );
    println!(
        "Был выход (другая стратегия разыгрывалась без гибели) за {depth} ходов до гибели: в {deaths_with_escape} из {deaths}"
    );
    println!(
        "Был бы выход, если пробовать ещё и 4 первых хода с обычным продолжением (отложенная идея): в {deaths_with_first_move_escape} из {deaths}"
    );
    println!(
        "Предсказаний гибели: {predicted}, сбылось в срок: {came_true} ({:.0} %)",
        pct(came_true as usize, predicted as usize)
    );
    let mut micros: Vec<u128> = all.iter().map(|t| t.micros).collect();
    micros.sort_unstable();
    let q = |p: f64| micros[((micros.len() as f64 - 1.0) * p) as usize];
    if !micros.is_empty() {
        println!(
            "Время розыгрыша на ход: медиана {} мкс, 99 % — до {} мкс, максимум {} мкс",
            q(0.5),
            q(0.99),
            q(1.0)
        );
    }
}
