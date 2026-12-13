//! Прогноз ходов других змеек (см. `docs/prediction.md`).
//!
//! Каждый ход для каждой змейки спрашиваем все модели (`models`): куда бы она пошла, если бы
//! играла так. На следующем ходу видим, куда она пошла на самом деле, и обновляем веса моделей
//! по формуле Байеса с забыванием. Прогноз на следующий ход — смесь моделей с этими весами.
//!
//! Для решений бота прогноз пересчитывается с погрешностью, измеренной по самой змейке
//! (`Track::calibrated_eps`): пока змейку угадываем плохо или знаем о ней мало, прогноз осторожен.
//! В дуэли можно включить отдельный прогноз по положению и длине (`duel`).
//! Обычные веса обновляются и тогда, чтобы использовать их на дальних шагах.
//! Где бот опирается на прогноз — раздел `[forecast]` в `settings.toml`.
//!
//! Напарники: если на поле есть змейка из нашей команды, это игра команда на команду. Тогда
//! напарник каждой змейки известен: у наших — наши, у остальных — остальные. Модели «+team»
//! смотрят на поле со знанием напарника, обычные — без него.

pub mod duel;
pub mod models;

use std::collections::HashMap;
use std::time::Instant;

use crate::api::{Battlesnake, Coord, GameState};
use crate::context::Context;
use crate::geometry::Direction;
use crate::settings::{PredictSettings, Settings};
use crate::team::Team;

pub use models::{Guess, Model, library};

// Параметры прогноза (`epsilon`, `forget` и другие) — раздел `[predict]` в `settings.toml`.

/// Вероятности четырёх ходов в порядке `Direction::ALL`.
pub type Probs = [f64; 4];

/// Прогнозы ходов на этот ход по id змейки (для `Context`).
pub type Forecasts = HashMap<String, Probs>;

/// Прогноз хода одной змейки.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    /// Вероятности модели дуэли, если она включена, иначе смесь по истории.
    pub probs: Probs,
    /// Использованы веса отдельной модели для дуэлей.
    pub duel_model: bool,
    /// Лидер библиотеки по истории и его доля, в том числе для дальних шагов.
    pub leader: usize,
    pub leader_weight: f64,
    /// Погрешность, с которой посчитан прогноз (`Track::calibrated_eps`).
    pub eps: f64,
}

/// Статистика угадываний по одной змейке.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    /// Сколько ходов змейки мы проверили.
    pub observed: u32,
    /// Сколько раз самый вероятный ход прогноза совпал с настоящим.
    pub hits: u32,
    /// То же для каждой модели отдельно.
    pub model_hits: Vec<u32>,
    /// Сколько ходов каждая модель была лидером по весу.
    pub leader_turns: Vec<u32>,
}

impl Stats {
    pub fn new(models: usize) -> Self {
        Self {
            model_hits: vec![0; models],
            leader_turns: vec![0; models],
            ..Self::default()
        }
    }

    pub fn add(&mut self, other: &Stats) {
        self.observed += other.observed;
        self.hits += other.hits;
        for (a, b) in self.model_hits.iter_mut().zip(&other.model_hits) {
            *a += b;
        }
        for (a, b) in self.leader_turns.iter_mut().zip(&other.leader_turns) {
            *a += b;
        }
    }

    /// Модель, которая дольше всех была лидером.
    pub fn main_model(&self) -> Option<usize> {
        let (i, &n) = self
            .leader_turns
            .iter()
            .enumerate()
            .max_by_key(|&(_, n)| n)?;
        (n > 0).then_some(i)
    }

    /// Одна строка для логов и отчётов: «угадано 71 % из 120 ходов, лидер eat (64 % ходов); модели: …».
    pub fn summary(&self, models: &[Model]) -> String {
        let pct = |a: u32, b: u32| (100 * a).checked_div(b).unwrap_or(0);
        let leader = self.main_model().map_or("—".to_string(), |i| {
            format!(
                "{} ({} % ходов)",
                models[i].name,
                pct(self.leader_turns[i], self.observed)
            )
        });
        let each: Vec<String> = models
            .iter()
            .zip(&self.model_hits)
            .filter(|(m, _)| m.is_deterministic())
            .map(|(m, &h)| format!("{} {} %", m.name, pct(h, self.observed)))
            .collect();
        format!(
            "угадано {} % из {} ходов, лидер {}; каждая модель: {}",
            pct(self.hits, self.observed),
            self.observed,
            leader,
            each.join(", ")
        )
    }
}

/// Что известно об одной змейке.
#[derive(Debug, Clone)]
pub struct Track {
    pub name: String,
    /// Логарифмы весов моделей (без нормировки).
    log_weights: Vec<f64>,
    /// Прогноз каждой модели на следующий ход и голова в момент прогноза.
    pending: Option<(Coord, Vec<Guess>)>,
    /// На каком ходу сделан `pending`.
    pending_turn: Option<u32>,
    /// Независимый прогноз для дуэли. История обычных моделей продолжает обновляться.
    duel: Option<Probs>,
    /// Недавние ходы и промахи прогноза с забыванием `predict.calibration_forget`.
    recent_seen: f64,
    recent_missed: f64,
    pub stats: Stats,
}

impl Track {
    fn new(name: &str, models: usize) -> Self {
        Self {
            name: name.to_string(),
            log_weights: vec![0.0; models],
            pending: None,
            pending_turn: None,
            duel: None,
            recent_seen: 0.0,
            recent_missed: 0.0,
            stats: Stats::new(models),
        }
    }

    /// Вероятность, что змейка сделает не тот ход, который прогноз считает самым вероятным,
    /// по её недавним ходам: (промахи + 1) / (ходы + 2). Пока ходов мало, близко к 50 %.
    /// Не меньше `predict.min_eps` и не больше `predict.max_eps`.
    pub fn calibrated_eps(&self, p: &PredictSettings) -> f64 {
        ((self.recent_missed + 1.0) / (self.recent_seen + 2.0)).clamp(p.min_eps, p.max_eps)
    }

    /// Нормированные веса моделей.
    pub fn weights(&self) -> Vec<f64> {
        let max = self
            .log_weights
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let exp: Vec<f64> = self.log_weights.iter().map(|w| (w - max).exp()).collect();
        let sum: f64 = exp.iter().sum();
        exp.into_iter().map(|e| e / sum).collect()
    }

    /// Смесь моделей с текущими весами; `eps` — погрешность моделей, называющих один ход.
    fn mixture(&self, guesses: &[Guess], eps: f64) -> Probs {
        let w = self.weights();
        let mut out = [0.0; 4];
        for (wm, g) in w.iter().zip(guesses) {
            for (o, pd) in out.iter_mut().zip(g.probs(eps)) {
                *o += wm * pd;
            }
        }
        out
    }

    /// Змейка сходила `dir`: проверяем прогноз и обновляем веса.
    fn learn(&mut self, dir: Direction, guesses: &[Guess], p: &PredictSettings) {
        let i = index(dir);
        self.stats.observed += 1;
        let hit = argmax(
            &self
                .duel
                .unwrap_or_else(|| self.mixture(guesses, p.epsilon)),
        ) == i;
        if hit {
            self.stats.hits += 1;
        }
        self.recent_seen = p.calibration_forget * self.recent_seen + 1.0;
        self.recent_missed = p.calibration_forget * self.recent_missed + f64::from(u8::from(!hit));
        let leader = argmax(&self.log_weights);
        self.stats.leader_turns[leader] += 1;
        for (m, g) in guesses.iter().enumerate() {
            let probs = g.probs(p.epsilon);
            if argmax(&probs) == i {
                self.stats.model_hits[m] += 1;
            }
            self.log_weights[m] = p.forget * self.log_weights[m] + probs[i].max(p.min_prob).ln();
        }
    }
}

/// Прогноз по одной игре.
#[derive(Debug, Default, Clone)]
pub struct Predictor {
    turn: Option<u32>,
    /// В игре была змейка из нашей команды: играем команда на команду.
    team_game: bool,
    tracks: HashMap<String, Track>,
}

impl Predictor {
    /// Учесть новое состояние: проверить прогнозы прошлого хода и сделать новые.
    /// `me` — id нашей змейки (её не отслеживаем), `team` — имена змеек нашей команды.
    /// Модели ходят с нашими `settings`, параметры обучения — `settings.predict`.
    pub fn observe(
        &mut self,
        gs: &GameState,
        models: &[Model],
        me: Option<&str>,
        team: &Team,
        settings: &Settings,
    ) {
        let is_me = |s: &Battlesnake| me == Some(s.id.as_str());
        let ours = |s: &Battlesnake| is_me(s) || team.contains(&s.name);
        if gs
            .board
            .snakes
            .iter()
            .any(|s| !is_me(s) && team.contains(&s.name))
        {
            self.team_game = true;
        }
        let consecutive = self.turn.is_some_and(|t| t + 1 == gs.turn);
        for snake in &gs.board.snakes {
            if is_me(snake) {
                continue;
            }
            let track = self
                .tracks
                .entry(snake.id.clone())
                .or_insert_with(|| Track::new(&snake.name, models.len()));
            if let Some((head, guesses)) = track.pending.take()
                && consecutive
                && let Some(dir) = step_between(head, snake.head)
            {
                track.learn(dir, &guesses, &settings.predict);
            }

            let mates = if self.team_game {
                teammates(gs, snake, &ours)
            } else {
                Team::default()
            };
            let view = as_seen_by(gs, snake);
            let now = Instant::now();
            let plain = Context::build(&view, now, &Team::default(), None, settings);
            let with_mates = (!mates.names().is_empty())
                .then(|| Context::build(&view, now, &mates, None, settings));
            let guesses = models
                .iter()
                .map(|m| {
                    let ctx = match &with_mates {
                        Some(c) if m.team_aware => c,
                        _ => &plain,
                    };
                    m.guess(ctx)
                })
                .collect();
            track.duel = duel::probabilities(&plain);
            track.pending = Some((snake.head, guesses));
            track.pending_turn = Some(gs.turn);
        }
        self.turn = Some(gs.turn);
    }

    /// Прогноз следующего хода змейки `id`, если по ней есть данные с этого хода.
    pub fn forecast(&self, id: &str, p: &PredictSettings) -> Option<Forecast> {
        let track = self.tracks.get(id)?;
        let (_, guesses) = track.pending.as_ref()?;
        let w = track.weights();
        let leader = argmax(&w);
        let eps = track.calibrated_eps(p);
        Some(Forecast {
            duel_model: track.duel.is_some(),
            probs: track.duel.unwrap_or_else(|| track.mixture(guesses, eps)),
            leader,
            leader_weight: w[leader],
            eps,
        })
    }

    /// На первом шаге используем готовый прогноз, дальше заново оцениваем положение
    /// обеих голов на разыгрываемой доске. Ходы розыгрыша не попадают в историю.
    pub(crate) fn duel_move(
        &self,
        gs: &GameState,
        snake: &Battlesnake,
        settings: &Settings,
        step: u32,
    ) -> Option<Direction> {
        if step > settings.predict.duel_model_depth || gs.board.snakes.len() != 2 {
            return None;
        }
        let cached = self
            .tracks
            .get(&snake.id)
            .filter(|t| step == 1 && t.pending_turn == Some(gs.turn))
            .and_then(|t| t.duel);
        let probs = cached.or_else(|| {
            let view = as_seen_by(gs, snake);
            let ctx = Context::build(&view, Instant::now(), &Team::default(), None, settings);
            duel::probabilities(&ctx)
        })?;
        Some(Direction::ALL[argmax(&probs)])
    }

    /// Прогнозы для всех змеек, сделанные на этом ходу (для `Context`).
    pub fn forecasts(&self, p: &PredictSettings) -> Forecasts {
        let Some(turn) = self.turn else {
            return Forecasts::new();
        };
        self.tracks
            .iter()
            .filter(|(_, t)| t.pending_turn == Some(turn))
            .filter_map(|(id, _)| Some((id.clone(), self.forecast(id, p)?.probs)))
            .collect()
    }

    /// Все змейки, по которым есть данные, по id.
    pub fn tracks(&self) -> impl Iterator<Item = (&str, &Track)> {
        self.tracks.iter().map(|(id, t)| (id.as_str(), t))
    }

    /// В игре была змейка из нашей команды: играем команда на команду.
    pub fn is_team_game(&self) -> bool {
        self.team_game
    }

    /// Стратегия-лидер змейки `id` для розыгрыша (`SPEC.md`, 3.4): модель с наибольшим весом
    /// среди тех, что называют ход (`random` не называет). При равных весах — более простая,
    /// а пока о змейке ничего не известно — самая простая.
    pub fn rollout_model(&self, id: &str, models: &[Model]) -> usize {
        let named = || {
            models
                .iter()
                .enumerate()
                .filter(|(_, m)| m.is_deterministic())
                .map(|(i, _)| i)
        };
        let first = named().next().unwrap_or(0);
        let Some(track) = self.tracks.get(id) else {
            return first;
        };
        let w = track.weights();
        named().fold(first, |best, i| if w[i] > w[best] { i } else { best })
    }
}

/// Куда пошла бы змейка `snake` в состоянии `gs`, если бы играла моделью `model`.
/// `me` — id нашей змейки, `team` — имена нашей команды, `team_game` — игра команда на команду
/// (`Predictor::is_team_game`): тогда модели «+team» знают напарников змейки.
pub fn model_move(
    gs: &GameState,
    snake: &Battlesnake,
    model: &Model,
    me: &str,
    team: &Team,
    team_game: bool,
    settings: &Settings,
) -> Direction {
    let ours = |s: &Battlesnake| s.id == me || team.contains(&s.name);
    let mates = if team_game && model.team_aware {
        teammates(gs, snake, &ours)
    } else {
        Team::default()
    };
    let view = as_seen_by(gs, snake);
    let ctx = Context::build(&view, Instant::now(), &mates, None, settings);
    match model.guess(&ctx) {
        Guess::Move(dir) => dir,
        Guess::Spread(p) => Direction::ALL[argmax(&p)],
    }
}

/// Напарники змейки `snake` в игре команда на команду: змейки её стороны. `ours` отличает
/// нашу сторону (мы и змейки из списка команды) от второй команды.
fn teammates(gs: &GameState, snake: &Battlesnake, ours: &impl Fn(&Battlesnake) -> bool) -> Team {
    let side = ours(snake);
    Team::new(
        gs.board
            .snakes
            .iter()
            .filter(|o| o.id != snake.id && ours(o) == side)
            .map(|o| o.name.as_str()),
    )
}

/// Состояние глазами змейки `snake`: она становится `you`.
fn as_seen_by(gs: &GameState, snake: &Battlesnake) -> GameState {
    let mut view = gs.clone();
    view.you = snake.clone();
    view
}

fn step_between(from: Coord, to: Coord) -> Option<Direction> {
    Direction::ALL.into_iter().find(|&d| from.step(d) == to)
}

fn index(dir: Direction) -> usize {
    Direction::ALL
        .iter()
        .position(|&d| d == dir)
        .expect("все направления в ALL")
}

/// Индекс наибольшего значения (первый при равенстве).
fn argmax(values: &[f64]) -> usize {
    let mut best = 0;
    for (i, &v) in values.iter().enumerate() {
        if v > values[best] {
            best = i;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{snake, state};

    /// Соперник три хода подряд идёт вправо вдоль нижнего края, к еде. Это объясняют модели
    /// с едой, и случайная модель должна им уступить.
    #[test]
    fn weights_follow_the_model_that_explains_moves() {
        let models = library();
        let mut predictor = Predictor::default();
        let food = [(6, 0)];
        let me = snake("me", &[(0, 6), (0, 5), (0, 4)], 90);
        let positions = [
            [(2, 0), (1, 0), (0, 0)],
            [(3, 0), (2, 0), (1, 0)],
            [(4, 0), (3, 0), (2, 0)],
            [(5, 0), (4, 0), (3, 0)],
        ];
        for (turn, body) in positions.iter().enumerate() {
            let mut gs = state(7, 7, me.clone(), vec![snake("op", body, 90)], &food);
            gs.turn = turn as u32;
            predictor.observe(
                &gs,
                &models,
                Some("me"),
                &Team::default(),
                Settings::defaults(),
            );
        }
        let (_, track) = predictor.tracks().find(|(id, _)| *id == "op").unwrap();
        assert_eq!(track.stats.observed, 3);
        let idx = |name| models.iter().position(|m| m.name == name).unwrap();
        let (eat, survive, random) = (idx("eat"), idx("survive"), idx("random"));
        assert_eq!(
            track.stats.model_hits[eat],
            3,
            "{}",
            track.stats.summary(&models)
        );
        // Первый ход угадывается не всегда: веса ещё равны, и две группы моделей спорят поровну.
        assert!(track.stats.hits >= 2, "{}", track.stats.summary(&models));
        let w = track.weights();
        assert!(w[eat] > w[survive] && w[eat] > w[random], "{w:?}");

        let p = &Settings::defaults().predict;
        let forecast = predictor.forecast("op", p).unwrap();
        assert!((forecast.probs.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        assert_eq!(
            Direction::ALL[argmax(&forecast.probs)],
            Direction::Right,
            "следующий ход — к еде"
        );
        assert!(predictor.forecast("me", p).is_none(), "себя не отслеживаем");
        assert_eq!(predictor.forecasts(p).len(), 1);
    }

    #[test]
    fn teams_are_inferred_from_our_list() {
        let gs = state(
            9,
            9,
            snake("me", &[(0, 0), (0, 1)], 90),
            vec![
                snake("mate", &[(8, 8), (8, 7)], 90),
                snake("e1", &[(0, 8), (0, 7)], 90),
                snake("e2", &[(8, 0), (8, 1)], 90),
            ],
            &[],
        );
        let team = Team::new(["mate"]);
        let ours = |s: &Battlesnake| s.id == "me" || team.contains(&s.name);
        let names = |t: Team| t.names().to_vec();
        let by_id = |id: &str| gs.board.snakes.iter().find(|s| s.id == id).unwrap();
        assert_eq!(names(teammates(&gs, by_id("e1"), &ours)), ["e2"]);
        assert_eq!(names(teammates(&gs, by_id("mate"), &ours)), ["me"]);
    }

    #[test]
    fn forecast_is_cautious_until_the_snake_proves_predictable() {
        let p = &Settings::defaults().predict;
        let mut track = Track::new("op", 1);
        assert_eq!(
            track.calibrated_eps(p),
            p.max_eps,
            "о змейке ничего не знаем"
        );
        let guess = [Guess::Move(Direction::Up)];
        for _ in 0..100 {
            track.learn(Direction::Up, &guess, p);
        }
        assert!(
            track.calibrated_eps(p) < 0.05,
            "{}",
            track.calibrated_eps(p)
        );
        for _ in 0..20 {
            track.learn(Direction::Down, &guess, p);
        }
        assert!(track.calibrated_eps(p) > 0.2, "{}", track.calibrated_eps(p));
    }

    #[test]
    fn skipped_turn_does_not_teach() {
        let models = library();
        let mut predictor = Predictor::default();
        let me = snake("me", &[(0, 6), (0, 5), (0, 4)], 90);
        let mut gs = state(
            7,
            7,
            me.clone(),
            vec![snake("op", &[(3, 3), (3, 2)], 90)],
            &[],
        );
        gs.turn = 5;
        predictor.observe(
            &gs,
            &models,
            Some("me"),
            &Team::default(),
            Settings::defaults(),
        );
        let mut gs = state(7, 7, me, vec![snake("op", &[(3, 4), (3, 3)], 90)], &[]);
        gs.turn = 7; // ход 6 пропущен
        predictor.observe(
            &gs,
            &models,
            Some("me"),
            &Team::default(),
            Settings::defaults(),
        );
        let (_, track) = predictor.tracks().next().unwrap();
        assert_eq!(track.stats.observed, 0);
    }
}
