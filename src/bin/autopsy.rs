//! Разбор гибели нашей змейки по записанным играм (см. `docs/bot.md`).
//!
//!   cargo run --release --bin autopsy -- games/arena/*.jsonl
//!   AUTOPSY_MOVES=moves.tsv cargo run --release --bin autopsy -- ...   # ещё и все ходы бота в файл
//!
//! Файл игры — запись сервера (`record.games_dir`): каждая строка — состояние, которое получил бот,
//! `you` — наша змейка. Утилита заново проигрывает игру нашим кодом с текущими настройками
//! (`settings.toml`) и смотрит последнее состояние, в котором мы ещё были живы:
//! какой ход выбрал бот, насколько он был опасен и был ли выход лучше.

use std::collections::BTreeMap;
use std::io::Write;
use std::time::Instant;

use snake_battle::api::GameState;
use snake_battle::context::{Context, Danger};
use snake_battle::predict::{self, Predictor};
use snake_battle::rollout;
use snake_battle::settings;
use snake_battle::strategy;
use snake_battle::team::Team;

/// Почему мы погибли — с точки зрения нашего бота на последнем ходу.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Verdict {
    /// Все ходы вели в стену или тело.
    NoExit,
    /// Безопасного хода не было, пришлось рискнуть (голова в голову, хвост соперника).
    ForcedRisk,
    /// Безопасный ход был, но только в карман меньше нашей длины.
    Pocket,
    /// Был хороший ход (безопасный и с простором), но бот выбрал другой.
    BadChoice,
    /// Выбранный ход выглядел хорошим, а мы всё равно погибли: соперник сделал неожиданное.
    Surprise,
}

impl Verdict {
    fn describe(self) -> &'static str {
        match self {
            Verdict::NoExit => "выхода не было: все ходы смертельны",
            Verdict::ForcedRisk => "безопасного хода не было, пришлось рискнуть",
            Verdict::Pocket => "безопасный ход был только в карман",
            Verdict::BadChoice => "хороший ход был, но бот выбрал другой",
            Verdict::Surprise => "ход выглядел хорошим, но соперник сделал неожиданное",
        }
    }
}

/// Сколько последних ходов перед гибелью считать «ходами перед гибелью».
const DRIVEN_BEFORE_DEATH: usize = 5;

/// Ходы, которые выбрала одна стратегия.
#[derive(Default)]
struct Driver {
    moves: usize,
    /// Из них ходов в клетку у стены.
    to_wall: usize,
    /// Из них ходов среди последних `DRIVEN_BEFORE_DEATH` перед гибелью.
    before_death: usize,
}

struct Death {
    game: String,
    turn: u32,
    verdict: Verdict,
    /// За сколько ходов до гибели у нас последний раз был хороший ход.
    cornered_for: u32,
    my_length: usize,
    longest_other: usize,
    others: usize,
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("использование: autopsy <игра.jsonl>...");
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

    let mut deaths = Vec::new();
    let mut survived = 0;
    let mut drivers: BTreeMap<&'static str, Driver> = BTreeMap::new();
    // Все ходы бота построчно (игра, ход, стратегия, направление) — для своих разборов.
    let mut moves_out = std::env::var("AUTOPSY_MOVES").ok().map(|path| {
        std::io::BufWriter::new(std::fs::File::create(&path).unwrap_or_else(|e| {
            eprintln!("не создать {path}: {e}");
            std::process::exit(2);
        }))
    });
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
        if !died {
            survived += 1;
        }

        let mut predictor = Predictor::default();
        let mut last_good_turn = 0;
        let mut final_state = None;
        let mut moves: Vec<(&'static str, bool)> = Vec::new();
        for gs in states
            .iter()
            .filter(|g| g.board.snakes.iter().any(|s| s.id == me))
        {
            predictor.observe(gs, &models, Some(&me), &team, &settings);
            let forecasts = predictor.forecasts(&settings.predict);
            let ctx = Context::build(gs, Instant::now(), &team, Some(&forecasts), &settings);
            if ctx.good_moves().next().is_some() {
                last_good_turn = gs.turn;
            }
            let inputs = rollout::Inputs {
                strategies: &strategies,
                models: &models,
                predictor: &predictor,
                team: &team,
            };
            let decision = rollout::decide_move(&ctx, &inputs);
            let chosen = ctx.move_info(decision.dir);
            let t = chosen.target;
            let to_wall =
                t.x == 0 || t.y == 0 || t.x == ctx.grid.width() - 1 || t.y == ctx.grid.height() - 1;
            moves.push((decision.strategy, to_wall));
            if let Some(out) = moves_out.as_mut() {
                let _ = writeln!(
                    out,
                    "{}\t{}\t{}\t{}",
                    gs.game.id,
                    gs.turn,
                    decision.strategy,
                    decision.dir.as_str()
                );
            }
            if !died {
                continue;
            }
            let verdict = if ctx.legal_moves().next().is_none() {
                Verdict::NoExit
            } else if !ctx.moves.iter().any(|m| m.danger() == Danger::Safe) {
                Verdict::ForcedRisk
            } else if ctx.good_moves().next().is_none() {
                Verdict::Pocket
            } else if chosen.danger() != Danger::Safe || chosen.space < ctx.me.length {
                Verdict::BadChoice
            } else {
                Verdict::Surprise
            };
            final_state = Some(Death {
                game: gs.game.id.clone(),
                turn: gs.turn,
                verdict,
                cornered_for: gs.turn - last_good_turn,
                my_length: ctx.me.length,
                longest_other: ctx
                    .opponents
                    .iter()
                    .chain(&ctx.allies)
                    .map(|o| o.length)
                    .max()
                    .unwrap_or(0),
                others: ctx.opponents.len() + ctx.allies.len(),
            });
        }
        deaths.extend(final_state);
        let last_moves = if died { DRIVEN_BEFORE_DEATH } else { 0 };
        for (i, &(name, to_wall)) in moves.iter().enumerate() {
            let d = drivers.entry(name).or_default();
            d.moves += 1;
            d.to_wall += usize::from(to_wall);
            d.before_death += usize::from(i + last_moves >= moves.len());
        }
    }

    println!(
        "Игр: {}, мы выжили до конца: {survived}, погибли: {}",
        deaths.len() + survived,
        deaths.len()
    );
    let mut by_verdict: BTreeMap<Verdict, Vec<&Death>> = BTreeMap::new();
    for d in &deaths {
        by_verdict.entry(d.verdict).or_default().push(d);
    }
    for (verdict, list) in &by_verdict {
        let early = list.iter().filter(|d| d.cornered_for >= 3).count();
        println!(
            "{:>3} — {} (из них загнаны за 3+ хода до гибели: {early})",
            list.len(),
            verdict.describe()
        );
    }
    let shorter = deaths
        .iter()
        .filter(|d| d.my_length < d.longest_other)
        .count();
    println!(
        "В момент гибели мы короче самой длинной змейки на поле: {shorter} из {}",
        deaths.len()
    );
    let mut cornered: Vec<u32> = deaths.iter().map(|d| d.cornered_for).collect();
    cornered.sort_unstable();
    if !cornered.is_empty() {
        println!(
            "Сколько ходов до гибели у нас уже не было хорошего хода: медиана {}, у четверти — {}+",
            cornered[cornered.len() / 2],
            cornered[cornered.len() * 3 / 4]
        );
    }
    let total: usize = drivers.values().map(|d| d.moves).sum();
    let total_before: usize = drivers.values().map(|d| d.before_death).sum();
    println!();
    println!(
        "Кто выбирал ходы: доля всех ходов, из её ходов — к стене, доля среди {DRIVEN_BEFORE_DEATH} ходов перед гибелью"
    );
    for (name, d) in &drivers {
        println!(
            "  {name:<9} {:>3} %   к стене {:>3} %   перед гибелью {:>3} %",
            (100 * d.moves).checked_div(total).unwrap_or(0),
            (100 * d.to_wall).checked_div(d.moves).unwrap_or(0),
            (100 * d.before_death)
                .checked_div(total_before)
                .unwrap_or(0)
        );
    }
    println!();
    println!("игра      ход  длина  самая длинная  соседей  загнаны за  вывод");
    for d in &deaths {
        println!(
            "{:<8} {:>4} {:>6} {:>14} {:>8} {:>11}  {}",
            &d.game[..8],
            d.turn,
            d.my_length,
            d.longest_other,
            d.others,
            d.cornered_for,
            d.verdict.describe()
        );
    }
}
