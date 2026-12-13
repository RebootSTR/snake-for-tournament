//! Решения бота по ходам — для визуального просмотра игр (`scripts/analysis/viewer.py`).
//!
//!   cargo run --release --bin replaydump -- <игры.jsonl> > решения.jsonl
//!
//! Файл игры — состояния глазами нашей змейки (`record.games_dir` или
//! `scripts/analysis/details_to_states.py`). Утилита заново проигрывает решения бота с текущими
//! настройками и для каждой игры печатает строку JSON: на каждом нашем ходу — что хотели
//! стратегии (`check`), обычный выбор по приоритету, выбор розыгрыша, итоги розыгрыша каждой
//! стратегии с разыгранным будущим, прогноз ходов соперников и модель, по которой каждый
//! из них ходит в розыгрыше.

use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::{Value, json};
use snake_battle::api::GameState;
use snake_battle::brain;
use snake_battle::context::Context;
use snake_battle::predict::{self, Predictor};
use snake_battle::rollout;
use snake_battle::settings;
use snake_battle::strategy;
use snake_battle::team::Team;

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("использование: replaydump <игра.jsonl>... > решения.jsonl");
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
        let mut turns: BTreeMap<String, Value> = BTreeMap::new();
        for gs in &states {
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
            let wants: BTreeMap<&str, Option<u32>> = strategies
                .iter()
                .map(|s| (s.name(), s.check(&ctx)))
                .collect();
            let outcomes: Vec<Value> = outcomes
                .iter()
                .map(|o| {
                    let trace: Vec<Vec<Value>> = o
                        .trace
                        .iter()
                        .map(|step| step.iter().map(|(id, c)| json!([id, c.x, c.y])).collect())
                        .collect();
                    json!({
                        "s": o.strategy,
                        "d": o.first.as_str(),
                        "die": o.died_at,
                        "sc": (o.score * 10.0).round() / 10.0,
                        "tr": trace,
                    })
                })
                .collect();
            let others: BTreeMap<&str, Value> = gs
                .board
                .snakes
                .iter()
                .filter(|s| s.id != me)
                .map(|s| {
                    let forecast = predictor.forecast(&s.id, &settings.predict);
                    let model = if forecast.as_ref().is_some_and(|f| f.duel_model) {
                        match s.length.cmp(&gs.you.length) {
                            std::cmp::Ordering::Less => "duel_shorter",
                            std::cmp::Ordering::Equal => "duel_equal",
                            std::cmp::Ordering::Greater => "duel_longer",
                        }
                    } else {
                        models[predictor.rollout_model(&s.id, &models)].name
                    };
                    let probs = forecast.map(|f| f.probs.map(|p| (p * 100.0).round() / 100.0));
                    (s.id.as_str(), json!({ "m": model, "p": probs }))
                })
                .collect();
            turns.insert(
                gs.turn.to_string(),
                json!({
                    "w": wants,
                    "u": [usual.strategy, usual.dir.as_str()],
                    "d": [decision.strategy, decision.dir.as_str()],
                    "o": outcomes,
                    "op": others,
                }),
            );
        }
        let line = json!({ "game": gs_id(&states), "me": me, "turns": turns });
        println!("{line}");
    }
}

fn gs_id(states: &[GameState]) -> String {
    states
        .first()
        .map(|g| g.game.id.clone())
        .unwrap_or_default()
}
