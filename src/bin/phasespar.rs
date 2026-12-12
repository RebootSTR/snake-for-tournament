//! Локальный расчёт хода и правил для scripts/sparring/phases.py.
//! Кадры без replies обучают прогноз по истории реальной игры.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::time::Instant;

use serde::Deserialize;
use serde_json::json;
use snake_battle::api::GameState;
use snake_battle::context::Context;
use snake_battle::geometry::Direction;
use snake_battle::predict::{self, Predictor};
use snake_battle::team::Team;
use snake_battle::{rollout, settings, sim, strategy};

#[derive(Deserialize)]
struct Request {
    state: GameState,
    replies: Option<BTreeMap<String, String>>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (settings, _) = settings::load_from_env()?;
    let strategies = strategy::select(Some(&settings.strategies.enabled.join(",")))?;
    let models = predict::library();
    let team = Team::new(settings.team.names.iter().map(String::as_str));
    let mut predictor = Predictor::default();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let Request { mut state, replies } = serde_json::from_str(&line?)?;
        if state.turn == 0 {
            predictor = Predictor::default();
        }
        predictor.observe(&state, &models, Some(&state.you.id), &team, &settings);
        let Some(replies) = replies else {
            continue;
        };
        let forecasts = predictor.forecasts(&settings.predict);
        let ctx = Context::build(&state, Instant::now(), &team, Some(&forecasts), &settings);
        let decision = rollout::decide_move(
            &ctx,
            &rollout::Inputs {
                strategies: &strategies,
                models: &models,
                predictor: &predictor,
                team: &team,
            },
        );
        let mut moves = Vec::new();
        for snake in &state.board.snakes {
            if snake.id == state.you.id {
                moves.push(decision.dir);
            } else {
                let reply = replies.get(&snake.id).ok_or("нет хода соперника")?;
                let direction = Direction::ALL
                    .into_iter()
                    .find(|dir| dir.as_str() == reply)
                    .ok_or("неизвестное направление")?;
                moves.push(direction);
            }
        }
        let eliminated = sim::step(&mut state.board, &moves);
        let death = eliminated.iter().find(|e| e.id == state.you.id);
        let snakes: Vec<_> = state
            .board
            .snakes
            .iter()
            .map(|s| {
                json!({
                    "id": s.id, "name": s.name, "health": s.health,
                    "head": s.head, "body": s.body, "length": s.length,
                })
            })
            .collect();
        let result = json!({
            "move": decision.dir,
            "death": death.map(|e| e.cause.as_str()),
            "snakes": snakes,
            "food": state.board.food,
        });
        serde_json::to_writer(&mut out, &result)?;
        writeln!(out)?;
        out.flush()?;
    }
    Ok(())
}
