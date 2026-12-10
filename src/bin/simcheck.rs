//! Проверка симулятора правил (`src/sim.rs`) на полных записях игр с Arena.
//!
//!   cargo run --release --bin simcheck -- games/arena/details/*.json
//!
//! Записи скачивает `scripts/analysis/fetch_details.py`. Для каждого хода каждой игры берём поле,
//! ходы всех змеек (по сдвигу головы в следующем кадре) и сравниваем результат симулятора
//! со следующим кадром: тела, здоровье, кто выбыл, почему и от кого. Новая еда, которую
//! движок положил после хода, симулятору не известна, поэтому еду проверяем так: всё,
//! что осталось у симулятора, должно лежать и в записи.

use std::collections::BTreeMap;

use serde::Deserialize;
use snake_battle::api::{Battlesnake, Board, Coord};
use snake_battle::geometry::Direction;
use snake_battle::sim::{self, Cause};

#[derive(Deserialize)]
struct Details {
    id: String,
    board: String,
    frames: Vec<Frame>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Frame {
    turn: u32,
    food: Vec<Xy>,
    snakes: Vec<FrameSnake>,
}

#[derive(Deserialize, Clone, Copy)]
struct Xy {
    #[serde(rename = "X")]
    x: i32,
    #[serde(rename = "Y")]
    y: i32,
}

impl From<Xy> for Coord {
    fn from(c: Xy) -> Self {
        Coord::new(c.x, c.y)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct FrameSnake {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    body: Vec<Xy>,
    health: i32,
    death: Option<Death>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Death {
    cause: String,
    turn: u32,
    eliminated_by: String,
}

impl FrameSnake {
    fn to_api(&self) -> Battlesnake {
        let body: Vec<Coord> = self.body.iter().map(|&c| c.into()).collect();
        Battlesnake {
            id: self.id.clone(),
            name: self.name.clone(),
            health: self.health,
            head: body[0],
            length: body.len(),
            body,
            squad: String::new(),
        }
    }
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("использование: simcheck <games/arena/details/*.json>...");
        std::process::exit(2);
    }
    let mut steps = 0u64;
    let mut exact = 0u64;
    let mut unknown_moves = 0u64;
    let mut problems: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut examples: Vec<String> = Vec::new();
    let mut games = 0;
    for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            eprintln!("не прочитать {file}");
            continue;
        };
        let details: Details = match serde_json::from_str(&text) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{file}: {e}");
                continue;
            }
        };
        games += 1;
        let (w, h) = details
            .board
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .unwrap_or((11, 11));
        for pair in details.frames.windows(2) {
            let (now, next) = (&pair[0], &pair[1]);
            let alive: Vec<&FrameSnake> = now.snakes.iter().filter(|s| s.death.is_none()).collect();
            if alive.is_empty() {
                continue;
            }
            let mut board = Board {
                width: w,
                height: h,
                food: now.food.iter().map(|&c| c.into()).collect(),
                hazards: Vec::new(),
                snakes: alive.iter().map(|s| s.to_api()).collect(),
            };
            let record = |id: &str| next.snakes.iter().find(|s| s.id == id);
            let moves: Vec<Direction> = board
                .snakes
                .iter()
                .map(|s| {
                    let new_head = record(&s.id).and_then(|r| r.body.first().copied());
                    new_head
                        .and_then(|nh| {
                            Direction::ALL
                                .into_iter()
                                .find(|&d| s.head.step(d) == Coord::from(nh))
                        })
                        .unwrap_or_else(|| {
                            unknown_moves += 1;
                            sim::default_move(s)
                        })
                })
                .collect();
            let eliminated = sim::step(&mut board, &moves);
            steps += 1;

            let mut bad: Vec<&'static str> = Vec::new();
            for s in &alive {
                let Some(rec) = record(&s.id) else {
                    bad.push("змейка пропала из записи");
                    continue;
                };
                let simulated = board.snakes.iter().find(|x| x.id == s.id);
                let gone = eliminated.iter().find(|e| e.id == s.id);
                match (&rec.death, simulated, gone) {
                    (None, Some(x), _) => {
                        let rec_body: Vec<Coord> = rec.body.iter().map(|&c| c.into()).collect();
                        if x.body != rec_body {
                            bad.push("тело не совпало");
                        }
                        if x.health != rec.health {
                            bad.push("здоровье не совпало");
                        }
                    }
                    (None, None, _) => bad.push("в записи жива, у симулятора выбыла"),
                    (Some(d), _, Some(e)) if d.turn == next.turn => {
                        if d.cause != e.cause.as_str() {
                            bad.push("другая причина выбывания");
                        }
                        let by_matters =
                            matches!(e.cause, Cause::SnakeCollision | Cause::HeadCollision);
                        if by_matters && e.by.as_deref() != Some(d.eliminated_by.as_str()) {
                            bad.push("другой убийца");
                        }
                    }
                    (Some(d), _, None) if d.turn == next.turn => {
                        bad.push("в записи выбыла, у симулятора жива")
                    }
                    (Some(_), _, _) => bad.push("выбыла раньше, но была в кадре живой"),
                }
            }
            let rec_food: Vec<Coord> = next.food.iter().map(|&c| c.into()).collect();
            if board.food.iter().any(|f| !rec_food.contains(f)) {
                bad.push("еда у симулятора, которой нет в записи");
            }
            if bad.is_empty() {
                exact += 1;
            } else {
                for b in &bad {
                    *problems.entry(b).or_default() += 1;
                }
                if examples.len() < 10 {
                    examples.push(format!(
                        "{} ход {}→{}: {}",
                        &details.id[..8],
                        now.turn,
                        next.turn,
                        bad.join(", ")
                    ));
                }
            }
        }
    }
    println!(
        "Игр: {games}, переходов между ходами: {steps}, совпали полностью: {exact} ({:.2} %)",
        100.0 * exact as f64 / steps.max(1) as f64
    );
    println!(
        "Ходов, которые не удалось восстановить по записи (взят ход «прямо»): {unknown_moves}"
    );
    for (kind, n) in &problems {
        println!("  {kind}: {n}");
    }
    for e in &examples {
        println!("  пример: {e}");
    }
    if exact != steps {
        std::process::exit(1);
    }
}
