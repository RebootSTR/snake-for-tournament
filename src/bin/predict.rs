//! Проверка прогноза ходов по записанным играм CLI (см. `docs/prediction.md`).
//!
//!   OUT=games scripts/team.sh 50
//!   cargo run --release --bin predict -- --team A1,A2 games/*.jsonl
//!
//! `--duel-features` выгружает JSONL с признаками ходов соперника для train_duel.py.
//! `--team` — имена змеек одной команды. Тогда утилита считает игру командной, как сервер
//! со списком команды: напарник каждой змейки известен.
//!
//! Для каждой змейки (по имени, суммарно по всем играм) печатает, как часто угадан её ход,
//! какая модель чаще всего лидировала и как часто угадывает каждая модель сама по себе.
//! В конце — как часто прогноз поменял бы ход нашего бота (`SNAKE_FORECAST=heads` и `food`),
//! если поставить его на место каждой змейки.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use snake_battle::api::{Battlesnake, GameState};
use snake_battle::brain;
use snake_battle::context::Context;
use snake_battle::predict::{self, Forecasts, Predictor, Stats};
use snake_battle::settings::{self, Settings};
use snake_battle::strategy;
use snake_battle::team::Team;

/// Режимы прогноза, для которых считаем, как часто меняется ход.
const MODES: [&str; 2] = ["heads", "food"];

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut team = Team::default();
    if let Some(i) = args.iter().position(|a| a == "--team") {
        if i + 1 >= args.len() {
            eprintln!("--team: нужен список имён через запятую");
            std::process::exit(2);
        }
        team = Team::new(args[i + 1].split(','));
        args.drain(i..=i + 1);
    }
    let export = args.first().is_some_and(|a| a == "--duel-features");
    if export {
        args.remove(0);
    }
    let files = args;
    if files.is_empty() {
        eprintln!("использование: predict [--team A1,A2] [--duel-features] <игра.jsonl>...");
        std::process::exit(2);
    }
    // Настройки — как у бота: settings.toml и переменные окружения (SNAKE_SET и другие).
    let (settings, source) = settings::load_from_env().unwrap_or_else(|e| {
        eprintln!("ошибка: {e}");
        std::process::exit(2);
    });
    if export {
        export_duels(&files, &settings).expect("не удалось выгрузить признаки дуэлей");
        return;
    }
    let mut plain = settings.clone();
    plain.forecast.heads = false;
    plain.forecast.food = false;
    let modes: Vec<Settings> = MODES
        .iter()
        .map(|&m| {
            let mut s = plain.clone();
            s.forecast.heads = m == "heads";
            s.forecast.food = m == "food";
            s
        })
        .collect();
    let models = predict::library();
    let mut by_name: BTreeMap<String, Stats> = BTreeMap::new();
    let mut spent = Duration::ZERO;
    let mut snake_turns = 0u64;
    let strategies = strategy::registry();
    let mut changed = [0u64; MODES.len()];

    for file in &files {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{file}: {e}");
                continue;
            }
        };
        let mut predictor = Predictor::default();
        // Первая строка — данные игры, последняя — итог; состояния ходов разбираются как GameState.
        for state in text
            .lines()
            .filter_map(|l| serde_json::from_str::<GameState>(l).ok())
        {
            let started = Instant::now();
            predictor.observe(&state, &models, None, &team, &settings);
            spent += started.elapsed();
            snake_turns += state.board.snakes.len() as u64;
            let forecasts = predictor.forecasts(&settings.predict);
            for snake in &state.board.snakes {
                for (i, mode) in modes.iter().enumerate() {
                    if changes_move(&state, snake, &team, &forecasts, &plain, mode, &strategies) {
                        changed[i] += 1;
                    }
                }
            }
        }
        for (_, track) in predictor.tracks() {
            by_name
                .entry(track.name.clone())
                .or_insert_with(|| Stats::new(models.len()))
                .add(&track.stats);
        }
    }

    let names: Vec<&str> = models.iter().map(|m| m.name).collect();
    println!(
        "Прогноз ходов: {} игр, настройки: {source}, модели: {}",
        files.len(),
        names.join(", ")
    );
    let mut total = Stats::new(models.len());
    for (name, stats) in &by_name {
        println!("{name:>8}: {}", stats.summary(&models));
        total.add(stats);
    }
    println!("{:>8}: {}", "все", total.summary(&models));
    if snake_turns > 0 {
        println!(
            "время: {:.0} мкс на змейку за ход",
            spent.as_secs_f64() * 1e6 / snake_turns as f64
        );
        let share: Vec<String> = MODES
            .iter()
            .zip(changed)
            .map(|(name, n)| format!("{name} — {:.1} %", 100.0 * n as f64 / snake_turns as f64))
            .collect();
        println!(
            "прогноз поменял бы ход нашего бота на месте змейки: {}",
            share.join(", ")
        );
    }
}

/// Поменял бы прогноз (настройки `with` вместо `plain`) ход нашего бота, если бы он играл за `snake`.
fn changes_move(
    state: &GameState,
    snake: &Battlesnake,
    team: &Team,
    forecasts: &Forecasts,
    plain: &Settings,
    with: &Settings,
    strategies: &[Box<dyn strategy::Strategy>],
) -> bool {
    let mut view = state.clone();
    view.you = snake.clone();
    // Команда этой змейки: её сторона по списку `--team`.
    let side = team.contains(&snake.name);
    let mates = Team::new(
        state
            .board
            .snakes
            .iter()
            .filter(|o| {
                o.id != snake.id && !team.names().is_empty() && team.contains(&o.name) == side
            })
            .map(|o| o.name.as_str()),
    );
    let now = Instant::now();
    let decide = |s: &Settings| {
        let ctx = Context::build(&view, now, &mates, Some(forecasts), s);
        brain::decide(&ctx, strategies).dir
    };
    decide(plain) != decide(with)
}

/// Вход — JSONL details_to_states.py. Реальные ответы берём отдельно из записи Arena.
fn export_duels(files: &[String], settings: &Settings) -> std::io::Result<()> {
    for file in files {
        for line in std::fs::read_to_string(file)?.lines() {
            let mut state: GameState = serde_json::from_str(line)?;
            if state.board.snakes.len() != 2 {
                continue;
            }
            let Some(other) = state.board.snakes.iter().find(|s| s.id != state.you.id) else {
                continue;
            };
            let relative = other.length.cmp(&state.you.length);
            state.you = other.clone();
            let ctx = Context::build(&state, Instant::now(), &Team::default(), None, settings);
            let x = ctx
                .moves
                .each_ref()
                .map(|m| predict::duel::features(&ctx, m));
            println!(
                "{}",
                serde_json::json!([state.game.id, state.turn, state.you.id, relative as i8, x])
            );
        }
    }
    Ok(())
}
