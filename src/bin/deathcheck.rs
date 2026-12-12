//! Парное сравнение настроек на позициях перед гибелью в записях Arena.
//! См. docs/local-testing.md. Итоги идут в stderr, результаты сценариев в JSONL идут в stdout.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use snake_battle::api::{Board, Coord, Game, GameState, Ruleset};
use snake_battle::context::Context;
use snake_battle::geometry::Direction;
use snake_battle::predict::{self, Model, Predictor};
use snake_battle::rollout;
use snake_battle::settings::{self, RolloutSettings, Settings};
use snake_battle::sim;
use snake_battle::strategy::{self, Strategy};
use snake_battle::team::Team;

#[path = "support/arena.rs"]
mod arena;

const USAGE: &str = "A_SET=rollout.enabled=false deathcheck games/*/details/*.json\n\
    --files-from FILE: список записей, один путь на строку\n\
    --rollout-variants FILE: JSON с именованными настройками [rollout] для A_SETTINGS\n\
    --opponents N: сценарии, начавшиеся с N другими живыми змейками (1–3)\n\
    --phase-entry: повтор каждого этапа от входа до его исходного конца, включая победы\n\
    A_SETTINGS / B_SETTINGS: файлы настроек, по умолчанию settings.toml\n\
    A_SET / B_SET: переопределения в формате SNAKE_SET\n\
    AHEAD: число ходов до гибели через запятую, по умолчанию 3,5,7,10\n\
    OUR_NAMES: имена наших змеек через запятую, по умолчанию FatTastySnakie,FatTastySnakie-Local";

#[derive(Deserialize)]
struct Recording {
    status: String,
    game_type: String,
    #[serde(flatten)]
    details: arena::Details,
}

struct Config {
    settings: Settings,
    strategies: Vec<Box<dyn Strategy>>,
    team: Team,
}

impl Config {
    fn load(side: &str) -> Result<Self, String> {
        let file = std::env::var(format!("{side}_SETTINGS"))
            .ok()
            .filter(|file| !file.is_empty())
            .unwrap_or_else(|| settings::DEFAULT_FILE.to_string());
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{side}: {file}: {e}"))?;
        let overrides = std::env::var(format!("{side}_SET")).ok();
        let settings = settings::from_sources(Some(&text), &|key| match key {
            "SNAKE_SET" => overrides.clone(),
            _ => None,
        })
        .map_err(|e| format!("{side}: {file}: {e}"))?;
        Self::new(settings)
    }

    fn new(settings: Settings) -> Result<Self, String> {
        let strategies = strategy::select(Some(&settings.strategies.enabled.join(",")))?;
        let team = Team::new(settings.team.names.iter().map(String::as_str));
        Ok(Self {
            settings,
            strategies,
            team,
        })
    }

    fn observe(&self, memory: &mut Predictor, gs: &GameState, models: &[Model]) {
        memory.observe(gs, models, Some(&gs.you.id), &self.team, &self.settings);
    }

    fn play(
        &self,
        gs: &mut GameState,
        mut memory: Predictor,
        steps: &[Step],
        models: &[Model],
        stop_at_advance: bool,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        let starting_snakes = gs.board.snakes.len();
        for step in steps {
            self.observe(&mut memory, gs, models);
            let forecasts = memory.forecasts(&self.settings.predict);
            let ctx = Context::build(
                gs,
                Instant::now(),
                &self.team,
                Some(&forecasts),
                &self.settings,
            );
            let decision = rollout::decide_move(
                &ctx,
                &rollout::Inputs {
                    strategies: &self.strategies,
                    models,
                    predictor: &memory,
                    team: &self.team,
                },
            );
            if outcome.first_changed_turn.is_none()
                && step.moves.get(gs.you.id.as_str()) != Some(&decision.dir)
            {
                outcome.first_changed_turn = Some(gs.turn);
            }
            let moves: Vec<_> = gs
                .board
                .snakes
                .iter()
                .map(|snake| {
                    if snake.id == gs.you.id {
                        return decision.dir;
                    }
                    if let Some(&direction) = step.moves.get(snake.id.as_str()) {
                        return direction;
                    }
                    // На исходной линии эта змейка уже выбыла. Сохраняем её на новом поле
                    // и доигрываем за неё одной и той же моделью для A и B.
                    outcome.fallback_moves += 1;
                    predict::model_move(
                        gs,
                        snake,
                        &models[0],
                        &gs.you.id,
                        &Team::default(),
                        false,
                        Settings::defaults(),
                    )
                })
                .collect();
            let eliminated = sim::advance(gs, &moves);
            if let Some(elimination) = eliminated.iter().find(|e| e.id == gs.you.id) {
                outcome.death_turn = Some(gs.turn);
                outcome.cause = Some(elimination.cause.as_str());
                break;
            }
            if outcome.advance_turn.is_none() && gs.board.snakes.len() < starting_snakes {
                outcome.advance_turn = Some(gs.turn);
            }
            if gs.board.snakes.len() == 1 || (stop_at_advance && outcome.advance_turn.is_some()) {
                break;
            }
            step.spawn_food(&mut gs.board);
        }
        outcome
    }
}

struct Step<'a> {
    moves: BTreeMap<&'a str, Direction>,
    spawned_food: Vec<Coord>,
}

impl<'a> Step<'a> {
    fn read(now: &'a arena::Frame, next: &arena::Frame, size: (i32, i32)) -> Result<Self, String> {
        let mut board = now.board(size.0, size.1);
        let moves: BTreeMap<_, _> = now
            .snakes
            .iter()
            .filter(|s| s.death.is_none())
            .map(|s| {
                let direction = next
                    .snakes
                    .iter()
                    .find(|other| other.id == s.id)
                    .and_then(|other| {
                        arena::direction((*s.body.first()?).into(), (*other.body.first()?).into())
                    })
                    .ok_or_else(|| {
                        format!("ход {}: неизвестно направление змейки {}", now.turn, s.name)
                    })?;
                Ok((s.id.as_str(), direction))
            })
            .collect::<Result<_, String>>()?;
        let directions: Vec<_> = board.snakes.iter().map(|s| moves[s.id.as_str()]).collect();
        let eliminated = sim::step(&mut board, &directions);
        let reference = next.board(size.0, size.1);
        // Контроль исходной линии: симуляция с настоящими ходами должна вернуть поле Arena.
        let alive_match = board.snakes.len() == reference.snakes.len()
            && board.snakes.iter().all(|s| {
                reference.snakes.iter().any(|other| {
                    other.id == s.id && other.body == s.body && other.health == s.health
                })
            });
        let deaths_match = eliminated.iter().all(|e| {
            let by_matters = matches!(
                e.cause,
                sim::Cause::SnakeCollision | sim::Cause::HeadCollision
            );
            next.snakes.iter().any(|s| {
                s.id == e.id
                    && s.death.as_ref().is_some_and(|d| {
                        d.turn == next.turn
                            && d.cause == e.cause.as_str()
                            && (!by_matters || e.by.as_deref() == Some(d.eliminated_by.as_str()))
                    })
            })
        });
        if !alive_match || !deaths_match || !board.food.iter().all(|c| reference.food.contains(c)) {
            return Err(format!(
                "ход {}: симуляция с записанными ходами разошлась с Arena",
                next.turn
            ));
        }
        let spawned_food = reference
            .food
            .into_iter()
            .filter(|c| !board.food.contains(c))
            .collect();
        Ok(Self {
            moves,
            spawned_food,
        })
    }

    fn spawn_food(&self, board: &mut Board) {
        for &cell in &self.spawned_food {
            if !board.food.contains(&cell) && !board.snakes.iter().any(|s| s.body.contains(&cell)) {
                board.food.push(cell);
            }
        }
    }
}

#[derive(Default, Serialize)]
struct Outcome {
    death_turn: Option<u32>,
    cause: Option<&'static str>,
    fallback_moves: usize,
    advance_turn: Option<u32>,
    first_changed_turn: Option<u32>,
}

#[derive(Serialize)]
struct Position<'a> {
    game: &'a str,
    snake: &'a str,
    name: &'a str,
    ahead: u32,
    start_turn: u32,
    opponents: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    death_turn: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    opponents_before_death: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cause: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    arena_advanced: Option<bool>,
}

enum Scenarios<'a> {
    BeforeDeath(&'a [u32]),
    PhaseEntry,
}

struct Replay<'a> {
    kind: Scenarios<'a>,
    opponents: Option<usize>,
    configs: &'a [Config],
    shared_history: bool,
    models: &'a [Model],
}

struct Window<'a> {
    start: usize,
    end: usize,
    death: Option<&'a arena::Death>,
    arena_advanced: Option<bool>,
}

struct Scenario<'a> {
    position: Position<'a>,
    outcomes: Vec<Outcome>,
}

#[derive(Serialize)]
struct Pair<'a> {
    #[serde(flatten)]
    position: &'a Position<'a>,
    a: &'a Outcome,
    b: &'a Outcome,
}

#[derive(Serialize)]
struct Batch<'a> {
    #[serde(flatten)]
    position: &'a Position<'a>,
    variants: BTreeMap<&'a str, &'a Outcome>,
}

#[derive(Default)]
struct Counts {
    total: usize,
    a_alive: usize,
    b_alive: usize,
    saved: usize,
    lost: usize,
}

impl Counts {
    fn add(&mut self, case: &Pair) {
        let a = case.a.death_turn.is_none();
        let b = case.b.death_turn.is_none();
        self.total += 1;
        self.a_alive += usize::from(a);
        self.b_alive += usize::from(b);
        self.saved += usize::from(!a && b);
        self.lost += usize::from(a && !b);
    }

    fn report(&self, ahead: u32, deaths: usize) {
        let Self {
            total,
            a_alive,
            b_alive,
            saved,
            lost,
        } = *self;
        let a = percent(a_alive, total);
        let b = percent(b_alive, total);
        let a_dead = total - a_alive;
        let rescued = if a_dead == 0 {
            "—".to_string()
        } else {
            format!("{:.1} %", percent(saved, a_dead))
        };
        eprintln!(
            "За {ahead} ходов · сценариев {total} из {deaths} · A {a_alive}/{total} ({a:.1} %) · B {b_alive}/{total} ({b:.1} %) · изменение {:+.1} п. п.",
            b - a
        );
        eprintln!(
            "  A погибла → B выжила: {saved}/{a_dead} ({rescued}) · A выжила → B погибла: {lost}"
        );
    }
}

fn percent(n: usize, total: usize) -> f64 {
    100.0 * n as f64 / total.max(1) as f64
}

fn living(frame: &arena::Frame) -> usize {
    frame.snakes.iter().filter(|s| s.death.is_none()).count()
}

fn phase_windows<'a>(frames: &'a [arena::Frame], snake: &str) -> Vec<Window<'a>> {
    let mut start = 0;
    let mut windows = Vec::new();
    for (index, pair) in frames.windows(2).enumerate() {
        if living(&pair[1]) >= living(&pair[0]) {
            continue;
        }
        let death = pair[1]
            .snakes
            .iter()
            .find(|s| s.id == snake)
            .and_then(|s| s.death.as_ref());
        windows.push(Window {
            start,
            end: index + 1,
            death,
            arena_advanced: Some(death.is_none()),
        });
        if death.is_some() || living(&pair[1]) <= 1 {
            break;
        }
        start = index + 1;
    }
    windows
}

fn scenarios<'a>(
    details: &'a arena::Details,
    names: &BTreeSet<&str>,
    replay: &Replay<'_>,
    deaths: &mut usize,
) -> Result<Vec<Scenario<'a>>, String> {
    let (width, height) = details
        .board
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<i32>().ok()?, h.parse::<i32>().ok()?)))
        .filter(|&(w, h)| w > 0 && h > 0)
        .ok_or_else(|| format!("неизвестный размер поля {:?}", details.board))?;
    let frames = &details.frames;
    let first = frames.first().ok_or("пустой список кадров")?;
    if first.turn != 0
        || !frames
            .windows(2)
            .all(|pair| pair[0].turn.checked_add(1) == Some(pair[1].turn))
    {
        return Err("нужна полная запись без пропущенных ходов, начиная с нулевого".to_string());
    }
    let game = Game {
        id: details.id.clone(),
        ruleset: Ruleset {
            name: "standard".to_string(),
            ..Ruleset::default()
        },
        map: "standard".to_string(),
        // Даже при минимальном time.budget_percent (1 %) есть минута на расчёт.
        timeout: 6_000_000,
        source: "arena".to_string(),
    };
    let mut cases = Vec::new();
    for snake in first
        .snakes
        .iter()
        .filter(|s| names.contains(s.name.as_str()))
    {
        let death = frames
            .last()
            .and_then(|f| f.snakes.iter().find(|s| s.id == snake.id))
            .and_then(|s| s.death.as_ref());
        *deaths += usize::from(death.is_some());
        let mut windows = match replay.kind {
            Scenarios::BeforeDeath(offsets) => death.map_or_else(Vec::new, |death| {
                offsets
                    .iter()
                    .rev()
                    .filter(|&&n| n <= death.turn)
                    .map(|&n| Window {
                        start: (death.turn - n) as usize,
                        end: death.turn as usize,
                        death: Some(death),
                        arena_advanced: None,
                    })
                    .collect()
            }),
            Scenarios::PhaseEntry => phase_windows(frames, &snake.id),
        };
        windows.retain(|w| {
            replay
                .opponents
                .is_none_or(|n| living(&frames[w.start]) == n + 1)
        });
        let (Some(first), Some(last)) = (windows.first(), windows.last()) else {
            continue;
        };
        let mut prefix = 0;
        let history_count = if replay.shared_history {
            1
        } else {
            replay.configs.len()
        };
        let mut memory = vec![Predictor::default(); history_count];
        let first_start = first.start;
        let steps = frames
            .get(first_start..=last.end)
            .ok_or("нет последнего кадра сценария")?
            .windows(2)
            .map(|pair| Step::read(&pair[0], &pair[1], (width, height)))
            .collect::<Result<Vec<_>, _>>()?;
        let state_at = |index: usize| -> Result<GameState, String> {
            let frame = &frames[index];
            let board = frame.board(width, height);
            let you = board
                .snakes
                .iter()
                .find(|s| s.id == snake.id)
                .cloned()
                .ok_or_else(|| {
                    format!("ход {}: нашей змейки нет на поле до её гибели", frame.turn)
                })?;
            Ok(GameState {
                game: game.clone(),
                turn: frame.turn,
                board,
                you,
            })
        };
        for window in windows {
            let start = window.start;
            for index in prefix..start {
                let state = state_at(index)?;
                for (config, predictor) in replay.configs.iter().zip(&mut memory) {
                    config.observe(predictor, &state, replay.models);
                }
            }
            prefix = start;
            let state = state_at(start)?;
            let steps = &steps[start - first_start..window.end - first_start];
            let position = Position {
                game: &details.id,
                snake: &snake.id,
                name: &snake.name,
                ahead: frames[window.end].turn - state.turn,
                start_turn: state.turn,
                opponents: state.board.snakes.len() - 1,
                death_turn: window.death.map(|d| d.turn),
                opponents_before_death: window.death.map(|_| living(&frames[window.end - 1]) - 1),
                cause: window.death.map(|d| d.cause.as_str()),
                arena_advanced: window.arena_advanced,
            };
            let outcomes = replay
                .configs
                .iter()
                .enumerate()
                .map(|(index, config)| {
                    let history = if replay.shared_history { 0 } else { index };
                    config.play(
                        &mut state.clone(),
                        memory[history].clone(),
                        steps,
                        replay.models,
                        window.arena_advanced.is_some(),
                    )
                })
                .collect();
            cases.push(Scenario { position, outcomes });
        }
    }
    Ok(cases)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let mut files = BTreeSet::new();
    let mut variants_path = None;
    let mut opponents = None;
    let mut phase_entry = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                eprintln!("{USAGE}");
                return Ok(());
            }
            "--files-from" => {
                let path = args.next().ok_or("укажите путь после --files-from")?;
                let list = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                files.extend(
                    list.lines()
                        .filter(|line| !line.is_empty())
                        .map(str::to_string),
                );
            }
            "--rollout-variants" => {
                variants_path = Some(args.next().ok_or("укажите путь после --rollout-variants")?);
            }
            "--opponents" => {
                let count = args
                    .next()
                    .ok_or("укажите число после --opponents")?
                    .parse()?;
                if !(1..=3).contains(&count) {
                    return Err("--opponents: нужно число от 1 до 3".into());
                }
                opponents = Some(count);
            }
            "--phase-entry" => phase_entry = true,
            _ => {
                files.insert(arg);
            }
        }
    }
    if files.is_empty() {
        eprintln!("{USAGE}");
        return Err("укажите записи игр".into());
    }
    let names = std::env::var("OUR_NAMES")
        .unwrap_or_else(|_| "FatTastySnakie,FatTastySnakie-Local".to_string());
    let names: BTreeSet<_> = names
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let offsets = std::env::var("AHEAD").unwrap_or_else(|_| "3,5,7,10".to_string());
    let offsets = offsets
        .split(',')
        .map(|s| s.trim().parse::<u32>())
        .collect::<Result<BTreeSet<_>, _>>()?;
    if offsets.contains(&0) || names.is_empty() {
        return Err("AHEAD должен содержать положительные числа, OUR_NAMES — имена змеек".into());
    }
    let offsets: Vec<_> = offsets.into_iter().collect();
    let base = Config::load("A")?;
    let (labels, configs) = if let Some(path) = variants_path {
        let variants: BTreeMap<String, RolloutSettings> =
            serde_json::from_slice(&std::fs::read(path)?)?;
        if variants.is_empty() {
            return Err("нужна хотя бы одна конфигурация розыгрыша".into());
        }
        let (labels, configs): (Vec<_>, Vec<_>) = variants
            .into_iter()
            .map(|(label, rollout)| {
                let mut settings = base.settings.clone();
                settings.rollout = rollout;
                settings
                    .validate()
                    .map_err(|error| format!("{label}: {error}"))?;
                Ok((label, Config::new(settings)?))
            })
            .collect::<Result<Vec<_>, String>>()?
            .into_iter()
            .unzip();
        (labels, configs)
    } else {
        (Vec::new(), vec![base, Config::load("B")?])
    };
    // В пакетном режиме отличаются только параметры розыгрыша. Модели в observe
    // используют стратегии без розыгрыша, поэтому до старта их история общая.
    let shared_history = !labels.is_empty();
    let models = predict::library();
    let replay = Replay {
        kind: if phase_entry {
            Scenarios::PhaseEntry
        } else {
            Scenarios::BeforeDeath(&offsets)
        },
        opponents,
        configs: &configs,
        shared_history,
        models: &models,
    };
    let mut ids = BTreeSet::new();
    let mut counts: BTreeMap<_, Counts> = BTreeMap::new();
    let mut deaths = 0;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for path in files {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        let game: Recording = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        if game.status != "finished" || game.game_type != "Standard" {
            return Err(format!("{path}: нужна законченная игра Standard").into());
        }
        if !ids.insert(game.details.id.clone()) {
            continue;
        }
        for case in scenarios(&game.details, &names, &replay, &mut deaths)
            .map_err(|e| format!("{path}: {e}"))?
        {
            let ahead = if phase_entry { 0 } else { case.position.ahead };
            let count = counts.entry((case.position.opponents, ahead)).or_default();
            if shared_history {
                let batch = Batch {
                    position: &case.position,
                    variants: labels
                        .iter()
                        .map(String::as_str)
                        .zip(&case.outcomes)
                        .collect(),
                };
                count.total += 1;
                serde_json::to_writer(&mut out, &batch)?;
            } else {
                let pair = Pair {
                    position: &case.position,
                    a: &case.outcomes[0],
                    b: &case.outcomes[1],
                };
                if phase_entry {
                    count.total += 1;
                } else {
                    count.add(&pair);
                }
                serde_json::to_writer(&mut out, &pair)?;
            }
            writeln!(out)?;
        }
    }
    out.flush()?;
    eprintln!(
        "Уникальных игр: {}. Гибелей наших змеек в архиве: {deaths}.",
        ids.len()
    );
    for ((opponents, ahead), count) in &counts {
        eprint!("1 на {opponents} · ");
        if phase_entry {
            eprintln!("сценариев от начала этапа {}", count.total);
        } else if shared_history {
            eprintln!("за {ahead} ходов · сценариев {} из {deaths}", count.total);
        } else {
            count.report(*ahead, deaths);
        }
    }
    if counts.is_empty() {
        return Err("нет сценариев с указанными параметрами".into());
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("deathcheck: {e}");
        std::process::exit(2);
    }
}
