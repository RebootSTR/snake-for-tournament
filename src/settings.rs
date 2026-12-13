//! Все настройки бота, которые можно крутить.
//!
//! Текущие значения с пояснениями — в `settings.toml` в корне репозитория. Здесь — значения
//! по умолчанию (если какой-то настройки в файле нет), загрузка и проверка.
//!
//! Откуда берутся значения, каждое следующее важнее предыдущего:
//! 1. значения по умолчанию (`Settings::default`);
//! 2. файл `settings.toml` из папки запуска или файл из `SNAKE_SETTINGS`;
//! 3. короткие переменные `SNAKE_STRATEGIES`, `SNAKE_TEAM`, `SNAKE_FORECAST`;
//! 4. `SNAKE_SET="раздел.имя=значение; …"` — для экспериментов.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use crate::strategy::{self, priority};

/// Файл настроек по умолчанию (в папке, из которой запущен бот).
pub const DEFAULT_FILE: &str = "settings.toml";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub strategies: StrategiesSettings,
    pub team: TeamSettings,
    pub time: TimeSettings,
    pub eat: EatSettings,
    pub hunt: HuntSettings,
    pub escape: EscapeSettings,
    pub squeeze: SqueezeSettings,
    pub control: ControlSettings,
    pub survive: SurviveSettings,
    pub safety: SafetySettings,
    pub forecast: ForecastSettings,
    pub predict: PredictSettings,
    pub rollout: RolloutSettings,
    #[serde(skip_serializing_if = "RolloutByOpponents::is_empty")]
    pub rollout_by_opponents: RolloutByOpponents,
    pub appearance: AppearanceSettings,
    pub record: RecordSettings,
    pub monitor: MonitorSettings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StrategiesSettings {
    /// Включённые стратегии.
    pub enabled: Vec<String>,
}

impl Default for StrategiesSettings {
    fn default() -> Self {
        Self {
            enabled: strategy::registry()
                .iter()
                .map(|s| s.name().to_string())
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TeamSettings {
    /// Имена змеек нашей команды на Arena.
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TimeSettings {
    /// Доля `game.timeout`, которую можно тратить на расчёт, в процентах.
    pub budget_percent: u64,
    /// Через сколько минут забыть игру, если `/end` не пришёл.
    pub game_memory_minutes: u64,
}

impl Default for TimeSettings {
    fn default() -> Self {
        Self {
            budget_percent: 70,
            game_memory_minutes: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EatSettings {
    /// Запас здоровья сверх расстояния до ближайшей еды: меньше — голод.
    pub health_margin: i32,
    /// На сколько хотим быть длиннее самого длинного соперника.
    pub length_lead: usize,
    /// Перевес, при котором перестаём награждать лишний рост в дуэли.
    pub duel_lead_limit: usize,
    pub trio_growth_penalty: f64,
    pub trio_lead_start: usize,
    pub trio_lead_limit: usize,
    pub trio_health_start: i32,
    pub trio_health_full: i32,
    /// Длина, при которой в тесноте перестаём награждать лишний рост в дуэли.
    pub duel_size_limit: usize,
    /// Приоритет при голоде.
    pub priority_hungry: u32,
    /// Приоритет, когда хотим расти.
    pub priority_grow: u32,
    /// Прогноз по еде: соперник, который приближается к еде с меньшей вероятностью, уходит от неё.
    pub rival_heading_min: f64,
}

impl Default for EatSettings {
    fn default() -> Self {
        Self {
            health_margin: 10,
            length_lead: 2,
            duel_lead_limit: 0,
            trio_growth_penalty: 0.0,
            trio_lead_start: 2,
            trio_lead_limit: 6,
            trio_health_start: 40,
            trio_health_full: 80,
            duel_size_limit: 0,
            priority_hungry: priority::URGENT,
            priority_grow: priority::NORMAL,
            rival_heading_min: 0.1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HuntSettings {
    /// Ниже этого здоровья не охотимся.
    pub min_health: i32,
    /// Минимальная территория до и после хода в долях своей длины. 0 — без ограничения.
    pub min_territory_ratio: f64,
    pub priority: u32,
}

impl Default for HuntSettings {
    fn default() -> Self {
        Self {
            min_health: 30,
            min_territory_ratio: 1.5,
            priority: priority::LOW,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EscapeSettings {
    pub priority: u32,
}

impl Default for EscapeSettings {
    fn default() -> Self {
        Self { priority: 70 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SqueezeSettings {
    pub max_distance: u32,
    pub min_territory_ratio: f64,
    /// В дуэли при достаточной длине и здоровье предпочитать загон лишней еде.
    pub duel_pressure: f64,
    pub duel_health: i32,
    pub priority_group: u32,
    pub priority_duel: u32,
    pub priority_mate: u32,
}

impl Default for SqueezeSettings {
    fn default() -> Self {
        Self {
            max_distance: 4,
            min_territory_ratio: 1.5,
            duel_pressure: 0.0,
            duel_health: 60,
            priority_group: 45,
            priority_duel: priority::HIGH,
            priority_mate: 80,
        }
    }
}

/// Отдельные поправки к розыгрышу по числу живых и перевесу в длине.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlSettings {
    pub duel_exit_weight: f64,
    pub duel_exit_horizon: u16,
    pub duel_exit_radius: i32,
    pub trio_supply_weight: f64,
    pub trio_supply_health: i32,
    pub trio_supply_lag: u16,
    pub duel_defense_range: u32,
    pub duel_defense_ratio: f64,
    pub duel_press: f64,
    pub duel_intercept_weight: f64,
    pub duel_parallel_weight: f64,
    pub duel_contain_weight: f64,
    pub duel_wall_cut_weight: f64,
    pub duel_intercept_range: u32,
    pub duel_intercept_rows: i32,
    pub duel_recover: f64,
    pub duel_all_moves: bool,
    pub duel_reply_depth: u32,
    pub duel_reply_budget_ms: u32,
    pub duel_check_head_win: bool,
    pub duel_pin_ratio: f64,
    pub duel_pin_weight: f64,
    pub duel_reserve_weight: f64,
    pub duel_reserve_fraction: f64,
    pub duel_fixed_cap: bool,
    pub duel_space_weight: f64,
    pub duel_food_weight: f64,
    pub duel_food_horizon: u16,
    pub duel_chain_weight: f64,
    pub duel_chain_capture: f64,
    pub duel_chain_horizon: u16,
    pub duel_chain_limit: u16,
    pub duel_chain_budget_ms: u32,
    pub duel_hold_depth: u32,
    pub duel_hold_budget_ms: u32,
    pub trio_setup: f64,
}

impl Default for ControlSettings {
    fn default() -> Self {
        Self {
            duel_exit_weight: 0.0,
            duel_exit_horizon: 8,
            duel_exit_radius: 1,
            trio_supply_weight: 0.0,
            trio_supply_health: 35,
            trio_supply_lag: 6,
            duel_defense_range: 0,
            duel_defense_ratio: 1.0,
            duel_press: 0.0,
            duel_intercept_weight: 0.0,
            duel_parallel_weight: 0.0,
            duel_contain_weight: 0.0,
            duel_wall_cut_weight: 0.0,
            duel_intercept_range: 6,
            duel_intercept_rows: 2,
            duel_recover: 0.0,
            duel_all_moves: false,
            duel_reply_depth: 0,
            duel_reply_budget_ms: 20,
            duel_check_head_win: false,
            duel_pin_ratio: 1.0,
            duel_pin_weight: 0.0,
            duel_reserve_weight: 0.0,
            duel_reserve_fraction: 0.8,
            duel_fixed_cap: false,
            duel_space_weight: 0.0,
            duel_food_weight: 0.0,
            duel_food_horizon: 8,
            duel_chain_weight: 0.0,
            duel_chain_capture: 0.0,
            duel_chain_horizon: 8,
            duel_chain_limit: 4,
            duel_chain_budget_ms: 3,
            duel_hold_depth: 5,
            duel_hold_budget_ms: 12,
            trio_setup: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SafetySettings {
    pub two_turn: bool,
    /// На каком расстоянии от клетки хода перебираем ответы змеек не короче нас.
    pub max_distance: u32,
    /// Предельная глубина проверки на принудительную гибель в дуэли. Ноль выключает её.
    pub duel_depth: u32,
    pub duel_extend_depth: u32,
    pub duel_extend_budget_ms: u32,
    pub duel_fallback_depth: u32,
    pub duel_win_depth: u32,
    pub duel_win_budget_ms: u32,
    pub duel_win_only_pinned: bool,
    pub duel_tail_depth: u32,
    pub duel_tail_budget_ms: u32,
    pub trio_depth: u32,
    pub four_depth: u32,
}

impl Default for SafetySettings {
    fn default() -> Self {
        Self {
            two_turn: true,
            max_distance: 3,
            duel_depth: 0,
            duel_extend_depth: 0,
            duel_extend_budget_ms: 10,
            duel_fallback_depth: 0,
            duel_win_depth: 0,
            duel_win_budget_ms: 10,
            duel_win_only_pinned: false,
            duel_tail_depth: 0,
            duel_tail_budget_ms: 10,
            trio_depth: 0,
            four_depth: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SurviveSettings {
    pub priority: u32,
}

impl Default for SurviveSettings {
    fn default() -> Self {
        Self {
            priority: priority::FALLBACK,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ForecastSettings {
    /// Гонка за едой учитывает прогноз.
    pub food: bool,
    /// Вероятность первого шага по кратчайшим маршрутам в дуэли.
    pub duel_food_routes: bool,
    /// Опасность столкновения голов учитывает прогноз.
    pub heads: bool,
    /// Для `heads`: змейка с меньшей вероятностью пойти в клетку не считается угрозой.
    pub head_risk_ignore: f64,
}

impl Default for ForecastSettings {
    fn default() -> Self {
        Self {
            food: true,
            duel_food_routes: false,
            heads: false,
            head_risk_ignore: 0.02,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PredictSettings {
    /// Погрешность моделей при обучении весов.
    pub epsilon: f64,
    /// Забывание весов моделей за ход.
    pub forget: f64,
    /// Нижняя граница вероятности хода при обучении.
    pub min_prob: f64,
    /// Забывание при оценке точности прогноза по змейке.
    pub calibration_forget: f64,
    /// Пределы погрешности прогноза для решений.
    pub min_eps: f64,
    pub max_eps: f64,
    /// Первые шаги розыгрыша с моделью для дуэлей. Ноль оставляет прогноз по истории.
    pub duel_model_depth: u32,
    pub duel_shorter: crate::predict::duel::Features,
    pub duel_equal: crate::predict::duel::Features,
    pub duel_longer: crate::predict::duel::Features,
}

impl Default for PredictSettings {
    fn default() -> Self {
        Self {
            epsilon: 0.15,
            forget: 0.9,
            min_prob: 0.001,
            calibration_forget: 0.98,
            min_eps: 0.005,
            max_eps: 0.5,
            duel_model_depth: 0,
            duel_shorter: Default::default(),
            duel_equal: Default::default(),
            duel_longer: Default::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceSettings {
    pub color: String,
    pub head: String,
    pub tail: String,
    pub author: String,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            color: "#E8590C".to_string(),
            head: "default".to_string(),
            tail: "default".to_string(),
            author: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecordSettings {
    /// Папка, куда записывать игры (по файлу `<игра>-<змейка>.jsonl`). Пусто — не записывать.
    pub games_dir: String,
}

/// Розыгрыш стратегий на несколько ходов вперёд (`SPEC.md`, разделы 3.4 и 3.5).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RolloutSettings {
    /// Выбирать стратегию розыгрышем. Выключено — обычный выбор по приоритету.
    pub enabled: bool,
    /// На сколько ходов вперёд разыгрывать.
    pub depth: u32,
    /// Оценка позиции в конце розыгрыша: очки за клетку нашей территории,
    pub territory_weight: f64,
    /// но не больше `territory_cap` × наша длина клеток (0 — без ограничения),
    pub territory_cap: f64,
    /// за клетку длины сверх самой длинной соседки (меньше — штраф),
    pub length_weight: f64,
    /// за единицу здоровья.
    pub health_weight: f64,
    /// за выбывшего врага, если мы остались живы.
    pub kill_weight: f64,
}

impl Default for RolloutSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            depth: 5,
            territory_weight: 1.0,
            territory_cap: 2.0,
            length_weight: 2.0,
            health_weight: 0.05,
            kill_weight: 8.0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RolloutByOpponents {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub one: Option<RolloutOverrides>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub two: Option<RolloutOverrides>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub three: Option<RolloutOverrides>,
}

impl RolloutByOpponents {
    fn is_empty(&self) -> bool {
        self.one.is_none() && self.two.is_none() && self.three.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RolloutOverrides {
    pub enabled: Option<bool>,
    pub depth: Option<u32>,
    pub territory_weight: Option<f64>,
    pub territory_cap: Option<f64>,
    pub length_weight: Option<f64>,
    pub health_weight: Option<f64>,
    pub kill_weight: Option<f64>,
}

impl RolloutOverrides {
    fn apply(&self, base: RolloutSettings) -> RolloutSettings {
        RolloutSettings {
            enabled: self.enabled.unwrap_or(base.enabled),
            depth: self.depth.unwrap_or(base.depth),
            territory_weight: self.territory_weight.unwrap_or(base.territory_weight),
            territory_cap: self.territory_cap.unwrap_or(base.territory_cap),
            length_weight: self.length_weight.unwrap_or(base.length_weight),
            health_weight: self.health_weight.unwrap_or(base.health_weight),
            kill_weight: self.kill_weight.unwrap_or(base.kill_weight),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonitorSettings {
    /// Пароль к прямой трансляции. Пустая строка отключает панель.
    pub password: String,
}

impl Settings {
    /// Настройки текущего хода по количеству других живых змеек, включая напарников.
    pub fn rollout_for(&self, opponents: usize) -> RolloutSettings {
        let overrides = match opponents {
            1 => &self.rollout_by_opponents.one,
            2 => &self.rollout_by_opponents.two,
            3 => &self.rollout_by_opponents.three,
            _ => return self.rollout,
        };
        overrides
            .as_ref()
            .map_or(self.rollout, |values| values.apply(self.rollout))
    }

    /// Значения по умолчанию, общие для всего процесса (для тестов и `Context::new`).
    pub fn defaults() -> &'static Settings {
        static DEFAULTS: LazyLock<Settings> = LazyLock::new(Settings::default);
        &DEFAULTS
    }

    /// Проверка значений: опечатки и сочетания, которые сломали бы бота.
    pub fn validate(&self) -> Result<(), String> {
        let enabled = self.strategies.enabled.join(",");
        if self.strategies.enabled.is_empty() {
            return Err("strategies.enabled: нужна хотя бы одна стратегия".into());
        }
        strategy::select(Some(&enabled)).map_err(|e| format!("strategies.enabled: {e}"))?;

        let range = |name: &str, v: f64, lo: f64, hi: f64| {
            if (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("{name} = {v}: нужно от {lo} до {hi}"))
            }
        };
        let p = &self.predict;
        range(
            "safety.duel_depth",
            f64::from(self.safety.duel_depth),
            0.0,
            12.0,
        )?;
        if self.safety.duel_extend_depth != 0
            && (self.safety.duel_depth == 0
                || self.safety.duel_extend_depth <= self.safety.duel_depth
                || self.safety.duel_extend_depth > 18)
        {
            return Err(
                "safety.duel_extend_depth требует включённой защиты и глубины больше duel_depth, до 18 включительно".into(),
            );
        }
        range(
            "safety.duel_extend_budget_ms",
            self.safety.duel_extend_budget_ms.into(),
            1.0,
            100.0,
        )?;
        range(
            "safety.duel_win_depth",
            f64::from(self.safety.duel_win_depth),
            0.0,
            12.0,
        )?;
        range(
            "safety.duel_win_budget_ms",
            f64::from(self.safety.duel_win_budget_ms),
            1.0,
            500.0,
        )?;
        if self.safety.duel_tail_depth != 0 {
            range(
                "safety.duel_tail_depth",
                self.safety.duel_tail_depth.into(),
                3.0,
                12.0,
            )?;
        }
        range(
            "safety.duel_tail_budget_ms",
            self.safety.duel_tail_budget_ms.into(),
            1.0,
            500.0,
        )?;
        if self.safety.duel_fallback_depth != 0
            && self.safety.duel_fallback_depth >= self.safety.duel_depth
        {
            return Err(
                "safety.duel_fallback_depth должен быть нулём или меньше duel_depth".into(),
            );
        }
        range(
            "safety.trio_depth",
            f64::from(self.safety.trio_depth),
            0.0,
            4.0,
        )?;
        range(
            "safety.four_depth",
            f64::from(self.safety.four_depth),
            0.0,
            3.0,
        )?;
        range(
            "squeeze.duel_pressure",
            self.squeeze.duel_pressure,
            0.0,
            1000.0,
        )?;
        range(
            "squeeze.duel_health",
            f64::from(self.squeeze.duel_health),
            1.0,
            100.0,
        )?;
        range("predict.epsilon", p.epsilon, 0.001, 0.75)?;
        range("predict.forget", p.forget, 0.0, 1.0)?;
        range("predict.min_prob", p.min_prob, 1e-9, 0.5)?;
        range("predict.calibration_forget", p.calibration_forget, 0.0, 1.0)?;
        range("predict.min_eps", p.min_eps, 0.0, 0.75)?;
        range("predict.max_eps", p.max_eps, p.min_eps, 0.75)?;
        range(
            "predict.duel_model_depth",
            p.duel_model_depth.into(),
            0.0,
            20.0,
        )?;
        for (name, weights) in [
            ("predict.duel_shorter", &p.duel_shorter),
            ("predict.duel_equal", &p.duel_equal),
            ("predict.duel_longer", &p.duel_longer),
        ] {
            if weights.iter().any(|w| !w.is_finite() || w.abs() > 100.0)
                || (p.duel_model_depth > 0 && weights.iter().all(|&w| w == 0.0))
            {
                return Err(format!(
                    "{name} требует конечных весов от −100 до 100 и ненулевой модели при включении"
                ));
            }
        }
        range(
            "forecast.head_risk_ignore",
            self.forecast.head_risk_ignore,
            0.0,
            1.0,
        )?;
        range(
            "eat.rival_heading_min",
            self.eat.rival_heading_min,
            0.0,
            1.0,
        )?;
        range(
            "time.budget_percent",
            self.time.budget_percent as f64,
            1.0,
            95.0,
        )?;
        for (section, r) in [
            ("rollout", self.rollout),
            ("rollout_by_opponents.one", self.rollout_for(1)),
            ("rollout_by_opponents.two", self.rollout_for(2)),
            ("rollout_by_opponents.three", self.rollout_for(3)),
        ] {
            for (field, value, min, max) in [
                ("depth", f64::from(r.depth), 1.0, 20.0),
                ("territory_weight", r.territory_weight, 0.0, 1000.0),
                ("territory_cap", r.territory_cap, 0.0, 50.0),
                ("length_weight", r.length_weight, 0.0, 1000.0),
                ("health_weight", r.health_weight, 0.0, 1000.0),
                ("kill_weight", r.kill_weight, 0.0, 1000.0),
            ] {
                range(&format!("{section}.{field}"), value, min, max)?;
            }
        }
        for (name, value) in [
            ("eat.trio_growth_penalty", self.eat.trio_growth_penalty),
            ("control.duel_exit_weight", self.control.duel_exit_weight),
            (
                "control.trio_supply_weight",
                self.control.trio_supply_weight,
            ),
            ("control.duel_press", self.control.duel_press),
            ("control.duel_pin_weight", self.control.duel_pin_weight),
            (
                "control.duel_wall_cut_weight",
                self.control.duel_wall_cut_weight,
            ),
            (
                "control.duel_contain_weight",
                self.control.duel_contain_weight,
            ),
            (
                "control.duel_intercept_weight",
                self.control.duel_intercept_weight,
            ),
            (
                "control.duel_parallel_weight",
                self.control.duel_parallel_weight,
            ),
            ("control.duel_recover", self.control.duel_recover),
            ("control.duel_space_weight", self.control.duel_space_weight),
            (
                "control.duel_reserve_weight",
                self.control.duel_reserve_weight,
            ),
            ("control.duel_food_weight", self.control.duel_food_weight),
            ("control.duel_chain_weight", self.control.duel_chain_weight),
            (
                "control.duel_chain_capture",
                self.control.duel_chain_capture,
            ),
            ("control.trio_setup", self.control.trio_setup),
        ] {
            range(name, value, 0.0, 1000.0)?;
        }
        range(
            "control.duel_pin_ratio",
            self.control.duel_pin_ratio,
            0.1,
            10.0,
        )?;
        range(
            "control.duel_reserve_fraction",
            self.control.duel_reserve_fraction,
            0.0,
            1.0,
        )?;
        range(
            "control.duel_intercept_range",
            self.control.duel_intercept_range.into(),
            1.0,
            20.0,
        )?;
        range(
            "control.duel_intercept_rows",
            self.control.duel_intercept_rows.into(),
            1.0,
            5.0,
        )?;
        range(
            "control.duel_food_horizon",
            self.control.duel_food_horizon.into(),
            1.0,
            100.0,
        )?;
        for (name, value) in [
            (
                "control.duel_chain_horizon",
                self.control.duel_chain_horizon,
            ),
            ("control.duel_chain_limit", self.control.duel_chain_limit),
        ] {
            range(name, value.into(), 2.0, 12.0)?;
        }
        range(
            "control.duel_chain_budget_ms",
            self.control.duel_chain_budget_ms.into(),
            1.0,
            100.0,
        )?;
        range(
            "control.duel_reply_depth",
            self.control.duel_reply_depth.into(),
            0.0,
            2.0,
        )?;
        range(
            "control.duel_reply_budget_ms",
            self.control.duel_reply_budget_ms.into(),
            1.0,
            100.0,
        )?;
        range(
            "control.duel_hold_depth",
            self.control.duel_hold_depth.into(),
            1.0,
            5.0,
        )?;
        range(
            "control.duel_hold_budget_ms",
            self.control.duel_hold_budget_ms.into(),
            1.0,
            500.0,
        )?;
        range(
            "control.duel_exit_horizon",
            self.control.duel_exit_horizon.into(),
            1.0,
            100.0,
        )?;
        range(
            "control.duel_exit_radius",
            self.control.duel_exit_radius.into(),
            1.0,
            5.0,
        )?;
        range(
            "control.trio_supply_health",
            self.control.trio_supply_health.into(),
            1.0,
            100.0,
        )?;
        range(
            "control.trio_supply_lag",
            self.control.trio_supply_lag.into(),
            1.0,
            100.0,
        )?;
        range(
            "hunt.min_territory_ratio",
            self.hunt.min_territory_ratio,
            0.0,
            50.0,
        )?;
        range(
            "squeeze.min_territory_ratio",
            self.squeeze.min_territory_ratio,
            1.0,
            50.0,
        )?;
        if self.time.game_memory_minutes == 0 {
            return Err("time.game_memory_minutes: нужна хотя бы 1 минута".into());
        }
        range(
            "control.duel_defense_ratio",
            self.control.duel_defense_ratio,
            0.0,
            50.0,
        )?;
        if self.eat.trio_lead_start >= self.eat.trio_lead_limit {
            return Err("eat.trio_lead_limit должен быть выше trio_lead_start".into());
        }
        if !(0 <= self.eat.trio_health_start
            && self.eat.trio_health_start < self.eat.trio_health_full
            && self.eat.trio_health_full <= 100)
        {
            return Err("нужно 0 ≤ eat.trio_health_start < eat.trio_health_full ≤ 100".into());
        }
        if self.eat.health_margin < 0 {
            return Err("eat.health_margin: не может быть меньше 0".into());
        }
        if self.eat.duel_lead_limit != 0 && self.eat.duel_lead_limit <= self.eat.length_lead.max(1)
        {
            return Err("eat.duel_lead_limit должен быть нулём или выше length_lead и 1".into());
        }

        // Инварианты приоритетов (см. README стратегий): голод важнее всего остального,
        // а survive — запасной вариант с самым низким приоритетом.
        let hungry = self.eat.priority_hungry;
        if hungry <= self.eat.priority_grow || hungry <= self.hunt.priority {
            return Err(format!(
                "eat.priority_hungry = {hungry}: голод должен быть важнее роста \
                 (eat.priority_grow) и охоты (hunt.priority)"
            ));
        }
        let lowest_other = self.eat.priority_grow.min(self.hunt.priority);
        if self.survive.priority >= lowest_other {
            return Err(format!(
                "survive.priority = {}: запасная стратегия должна быть ниже всех остальных",
                self.survive.priority
            ));
        }
        let is_enabled = |name| self.strategies.enabled.iter().any(|s| s.trim() == name);
        if is_enabled("escape")
            && !(self.eat.priority_grow.max(self.hunt.priority) < self.escape.priority
                && self.escape.priority < hungry)
        {
            return Err("escape.priority: должен быть выше роста и охоты и ниже голода".into());
        }
        let squeeze = &self.squeeze;
        if is_enabled("squeeze")
            && !(self.hunt.priority < squeeze.priority_group
                && self.eat.priority_grow < squeeze.priority_duel
                && squeeze.priority_group.max(squeeze.priority_duel) < squeeze.priority_mate
                && squeeze.priority_mate < hungry)
        {
            return Err(
                "приоритеты [squeeze]: в группе выше охоты, в дуэли выше роста; \
                 мат выше обоих, но ниже голода"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Загрузить настройки так же, как бот при запуске: файл, переменные окружения, проверка.
/// Возвращает настройки и откуда они взяты (для лога).
pub fn load_from_env() -> Result<(Settings, String), String> {
    let env = |k: &str| std::env::var(k).ok();
    let (text, source) = match env("SNAKE_SETTINGS").filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
            (Some(text), path)
        }
        None => match std::fs::read_to_string(DEFAULT_FILE) {
            Ok(text) => (Some(text), DEFAULT_FILE.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                None,
                format!("значения по умолчанию: файла {DEFAULT_FILE} нет"),
            ),
            Err(e) => return Err(format!("{DEFAULT_FILE}: {e}")),
        },
    };
    let settings = from_sources(text.as_deref(), &env)
        .map_err(|e| format!("настройки (файл {source} и переменные SNAKE_*): {e}"))?;
    Ok((settings, source))
}

/// Собрать настройки из текста файла (`None` — файла нет) и переменных окружения `env`.
pub fn from_sources(
    file: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Settings, String> {
    let mut table = match file {
        Some(text) => text.parse::<Table>().map_err(|e| e.to_string())?,
        None => Table::new(),
    };
    apply_shortcuts(&mut table, env)?;
    if let Some(set) = env("SNAKE_SET") {
        apply_set(&mut table, &set)?;
    }
    let settings: Settings = Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| e.to_string())?;
    settings.validate()?;
    Ok(settings)
}

/// `SNAKE_STRATEGIES`, `SNAKE_TEAM`, `SNAKE_FORECAST`.
fn apply_shortcuts(table: &mut Table, env: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let list = |s: &str| -> Vec<Value> {
        s.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(|x| Value::String(x.to_string()))
            .collect()
    };
    // Пустая SNAKE_STRATEGIES ничего не меняет: так скрипты передают «не задано».
    if let Some(s) = env("SNAKE_STRATEGIES").filter(|s| !s.trim().is_empty()) {
        set_path(table, "strategies.enabled", Value::Array(list(&s)))?;
    }
    // Пустая SNAKE_TEAM означает «напарников нет».
    if let Some(s) = env("SNAKE_TEAM") {
        set_path(table, "team.names", Value::Array(list(&s)))?;
    }
    if let Some(s) = env("SNAKE_FORECAST").filter(|s| !s.trim().is_empty()) {
        let (mut food, mut heads) = (false, false);
        if s.trim() != "off" {
            for part in s.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                match part {
                    "food" => food = true,
                    "heads" => heads = true,
                    other => {
                        return Err(format!(
                            "SNAKE_FORECAST: неизвестное {other:?}, есть: food, heads, off"
                        ));
                    }
                }
            }
        }
        set_path(table, "forecast.food", Value::Boolean(food))?;
        set_path(table, "forecast.heads", Value::Boolean(heads))?;
    }
    Ok(())
}

/// `SNAKE_SET="eat.length_lead=1; forecast.heads=true; team.names=[\"a\",\"b\"]"`.
/// Значение читается как в TOML; если не получилось — как строка.
fn apply_set(table: &mut Table, set: &str) -> Result<(), String> {
    for item in set.split(';').map(str::trim).filter(|x| !x.is_empty()) {
        let (path, raw) = item
            .split_once('=')
            .ok_or_else(|| format!("SNAKE_SET: {item:?} — нужно раздел.имя=значение"))?;
        let raw = raw.trim();
        let value = format!("v = {raw}")
            .parse::<Table>()
            .ok()
            .and_then(|mut t| t.remove("v"))
            .unwrap_or_else(|| Value::String(raw.to_string()));
        set_path(table, path.trim(), value)?;
    }
    Ok(())
}

fn set_path(table: &mut Table, path: &str, value: Value) -> Result<(), String> {
    let mut parts: Vec<&str> = path.split('.').collect();
    let last = parts
        .pop()
        .filter(|s| !s.is_empty())
        .ok_or("пустое имя настройки")?;
    let mut current = table;
    for part in parts {
        current = current
            .entry(part)
            .or_insert_with(|| Value::Table(Table::new()))
            .as_table_mut()
            .ok_or_else(|| format!("{path}: {part} — не раздел"))?;
    }
    current.insert(last.to_string(), value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO_FILE: &str = include_str!("../settings.toml");

    fn no_env(_: &str) -> Option<String> {
        None
    }

    /// Все ключи таблицы `a`, которых нет в `b` (через точку).
    fn missing_keys(a: &Table, b: &Table, prefix: &str, out: &mut Vec<String>) {
        for (k, v) in a {
            let path = format!("{prefix}{k}");
            match (v, b.get(k)) {
                (Value::Table(ta), Some(Value::Table(tb))) => {
                    missing_keys(ta, tb, &format!("{path}."), out)
                }
                (_, Some(_)) => {}
                (_, None) => out.push(path),
            }
        }
    }

    #[test]
    fn defaults_are_valid() {
        Settings::default().validate().unwrap();
    }

    #[test]
    fn repo_baseline_combines_setup_lead_and_duel_prediction() {
        let baseline = from_sources(Some(REPO_FILE), &no_env).unwrap();
        assert_eq!(
            baseline.control,
            ControlSettings {
                trio_setup: 4.0,
                duel_check_head_win: true,
                duel_space_weight: 24.0,
                duel_food_weight: 4.0,
                duel_hold_depth: 1,
                ..Default::default()
            }
        );
        assert_eq!(baseline.predict.duel_model_depth, 10);
        assert_eq!(baseline.safety.duel_depth, 12);
        assert_eq!(baseline.safety.duel_win_depth, 0);
        assert!(!baseline.forecast.duel_food_routes);
        assert_eq!(baseline.eat.duel_lead_limit, 3);
        assert_eq!(baseline.rollout_for(1).depth, 10);
        assert_eq!(baseline.rollout.depth, 5);
        assert_eq!(baseline.rollout_for(2), baseline.rollout);
        assert_eq!(baseline.rollout_for(3), baseline.rollout);
        let old = from_sources(Some(REPO_FILE), &|key| {
            (key == "SNAKE_SET").then(|| "control.trio_setup=0;eat.duel_lead_limit=0".to_owned())
        })
        .unwrap();
        assert_eq!(old.control.trio_setup, 0.0);
        assert_eq!(old.eat.duel_lead_limit, 0);
        for key in ["duel_press", "duel_recover", "trio_setup"] {
            let text = format!("[control]\n{key} = -1");
            let err = from_sources(Some(&text), &no_env).unwrap_err();
            assert!(err.contains(&format!("control.{key}")));
        }
        let live = from_sources(Some("[control]\nduel_press = 8"), &no_env).unwrap();
        assert_eq!(live.control.duel_press, 8.0);
        assert_eq!(live.control.duel_recover, 0.0);
        assert_eq!(live.control.trio_setup, 0.0);
    }

    #[test]
    fn repo_file_is_valid_and_lists_every_setting() {
        from_sources(Some(REPO_FILE), &no_env).unwrap();
        let file: Table = REPO_FILE.parse().unwrap();
        let defaults = match Value::try_from(Settings::default()).unwrap() {
            Value::Table(t) => t,
            _ => unreachable!(),
        };
        let mut missing = Vec::new();
        missing_keys(&defaults, &file, "", &mut missing);
        assert!(
            missing.is_empty(),
            "в settings.toml нет настроек: {missing:?}"
        );
    }

    #[test]
    fn typos_and_bad_values_are_errors() {
        assert!(from_sources(Some("[eat]\nhealth_marjin = 5"), &no_env).is_err());
        assert!(from_sources(Some("[eat]\nduel_lead_limit = 2"), &no_env).is_err());
        assert!(from_sources(Some("[eat]\nduel_size_limit = -1"), &no_env).is_err());
        assert!(from_sources(Some("[eat]\nhealth_margin = \"много\""), &no_env).is_err());
        assert!(from_sources(Some("[strategies]\nenabled = [\"fly\"]"), &no_env).is_err());
        let err = from_sources(Some("[hunt]\npriority = 95"), &no_env).unwrap_err();
        assert!(err.contains("голод"), "{err}");
        assert!(from_sources(Some("[survive]\npriority = 45"), &no_env).is_err());
        assert!(from_sources(Some("[escape]\npriority = 50"), &no_env).is_err());
        assert!(from_sources(Some("[squeeze]\npriority_duel = 45"), &no_env).is_err());
        assert!(from_sources(Some("[rollout]\nkill_weight = -1"), &no_env).is_err());
    }

    #[test]
    fn older_strategy_lists_keep_their_priority_range() {
        let file =
            "[strategies]\nenabled = ['eat', 'hunt', 'survive']\n[eat]\npriority_hungry = 60";
        assert!(from_sources(Some(file), &no_env).is_ok());
    }

    #[test]
    fn rollout_overrides_inherit_current_base_and_round_trip() {
        let text = "[rollout]\ndepth = 6\n[rollout_by_opponents.one]\nenabled = false\n\
                    [rollout_by_opponents.three]\nterritory_cap = 1.5";
        let env =
            |key: &str| (key == "SNAKE_SET").then(|| "rollout_by_opponents.two.depth=9".to_owned());
        let settings = from_sources(Some(text), &env).unwrap();
        assert!(!settings.rollout_for(1).enabled);
        assert_eq!(settings.rollout_for(1).depth, 6);
        assert_eq!(settings.rollout_for(2).depth, 9);
        assert_eq!(settings.rollout_for(3).territory_cap, 1.5);
        assert_eq!(settings.rollout_for(4), settings.rollout);
        let serialized = toml::to_string(&settings).unwrap();
        assert_eq!(from_sources(Some(&serialized), &no_env).unwrap(), settings);
        let err = from_sources(Some("[rollout_by_opponents.two]\ndepth = 0"), &no_env).unwrap_err();
        assert!(err.contains("rollout_by_opponents.two.depth"));
    }

    #[test]
    fn environment_overrides_file() {
        let file = "[eat]\nlength_lead = 4\n[team]\nnames = [\"x\"]";
        let env = |k: &str| match k {
            "SNAKE_SET" => {
                Some("eat.length_lead=3; forecast.heads=true; appearance.color=#123456".into())
            }
            "SNAKE_TEAM" => Some(String::new()),
            "SNAKE_FORECAST" => Some("off".into()),
            "SNAKE_STRATEGIES" => Some("eat, survive".into()),
            _ => None,
        };
        let s = from_sources(Some(file), &env).unwrap();
        assert_eq!(s.eat.length_lead, 3, "SNAKE_SET важнее файла");
        assert!(s.forecast.heads, "SNAKE_SET важнее SNAKE_FORECAST");
        assert!(!s.forecast.food);
        assert_eq!(
            s.appearance.color, "#123456",
            "не TOML — читается как строка"
        );
        assert!(
            s.team.names.is_empty(),
            "пустая SNAKE_TEAM — напарников нет"
        );
        assert_eq!(s.strategies.enabled, ["eat", "survive"]);

        let only_file = from_sources(Some(file), &no_env).unwrap();
        assert_eq!(only_file.eat.length_lead, 4);
        assert_eq!(
            only_file.eat.health_margin, 10,
            "чего нет в файле — по умолчанию"
        );
        assert_eq!(only_file.team.names, ["x"]);
    }
}
