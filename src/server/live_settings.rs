use std::fmt::Display;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use toml::Table;

use super::{AppState, Configuration};
use crate::settings::Settings;

pub(super) fn router(state: AppState, token: &str) -> Result<Router, String> {
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("SNAKE_SETTINGS_TOKEN: нужно 64 шестнадцатеричных символа".into());
    }

    Ok(Router::new()
        .route("/admin/settings", get(current).put(update).delete(reset))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .route_layer(middleware::from_fn_with_state(token.to_owned(), authorize))
        .with_state(state))
}

async fn authorize(
    State(token): State<String>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let supplied = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|header| header.as_bytes().strip_prefix(b"Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !bool::from(token.as_bytes().ct_eq(supplied)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(request).await)
}

async fn current(State(app): State<AppState>) -> Json<Value> {
    response(&app.current())
}

async fn update(
    State(app): State<AppState>,
    body: Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let text = std::str::from_utf8(&body).map_err(invalid_settings)?;
    let settings = apply_revision(&app.baseline.settings, text).map_err(invalid_settings)?;
    let config = Configuration::new(settings).map_err(invalid_settings)?;
    Ok(response(&app.activate(config)))
}

async fn reset(State(app): State<AppState>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let config = Configuration::new(app.baseline.settings.clone()).map_err(invalid_settings)?;
    Ok(response(&app.activate(config)))
}

fn response(config: &Configuration) -> Json<Value> {
    let mut settings = json!(config.settings);
    settings["monitor"] = json!({ "enabled": !config.settings.monitor.password.is_empty() });
    Json(json!({ "revision": config.revision, "settings": settings }))
}

fn invalid_settings(error: impl Display) -> (StatusCode, Json<Value>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({ "error": error.to_string() })),
    )
}

fn apply_revision(baseline: &Settings, text: &str) -> Result<Settings, String> {
    let revision: Table = text.parse::<Table>().map_err(|error| error.to_string())?;
    let mut merged = Table::try_from(baseline).map_err(|error| error.to_string())?;
    merge(&mut merged, revision);
    let settings: Settings = merged
        .try_into()
        .map_err(|error: toml::de::Error| error.to_string())?;
    // Путь для записи сырых запросов задаётся при запуске сервера.
    if settings.record != baseline.record {
        return Err("record.games_dir можно менять только при запуске сервера".into());
    }
    if settings.monitor != baseline.monitor {
        return Err("monitor.password можно менять только при запуске сервера".into());
    }
    settings.validate()?;
    Ok(settings)
}

fn merge(base: &mut Table, revision: Table) {
    for (key, value) in revision {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(base_section)), toml::Value::Table(revision_section)) => {
                merge(base_section, revision_section);
            }
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn duel_position_profile_is_atomic_and_resettable() {
        use axum::body::Body;
        use tower::ServiceExt;

        let dir = tempfile::tempdir().unwrap();
        let store =
            crate::appearance::AppearanceStore::load_file(dir.path().join("look.toml")).await;
        let base: Settings = toml::from_str(include_str!("../../settings.toml")).unwrap();
        let app = AppState::with_appearance(base.clone(), store).unwrap();
        let token = "a".repeat(64);
        let admin = router(app.clone(), &token).unwrap();
        let send = |method, body: &'static str| {
            let request = Request::builder()
                .method(method)
                .uri("/admin/settings")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::from(body))
                .unwrap();
            admin.clone().oneshot(request)
        };
        let existing = app.game("before".to_owned());
        let profile = include_str!("../../scripts/duel-position.toml");
        assert_eq!(send("PUT", profile).await.unwrap().status(), StatusCode::OK);
        let enabled = app.game("after".to_owned());
        let cfg = &enabled.config.settings;
        assert!(cfg.control.duel_fixed_cap);
        assert_eq!(cfg.control.duel_space_weight, 24.0);
        assert_eq!(cfg.control.duel_food_weight, 4.0);
        assert_eq!(cfg.control.trio_setup, base.control.trio_setup);
        assert_eq!(cfg.eat, base.eat);
        assert_eq!(existing.config.settings, base);
        for invalid in [
            "control.duel_fixed_cap=1",
            "control.duel_space_weight=-1",
            "control.duel_food_weight=nan",
            "control.duel_food_horizon=0",
            "control.duel_hold_depth=6",
            "control.duel_hold_budget_ms=0",
        ] {
            assert_eq!(
                send("PUT", invalid).await.unwrap().status(),
                StatusCode::UNPROCESSABLE_ENTITY
            );
            assert_eq!(app.current().revision, enabled.config.revision);
        }
        let changed = "[control]\nduel_hold_depth=3\nduel_hold_budget_ms=7\nduel_food_horizon=6\nduel_food_weight=1.5";
        assert_eq!(send("PUT", changed).await.unwrap().status(), StatusCode::OK);
        let now = app.current();
        let c = &now.settings.control;
        assert_eq!(
            (
                c.duel_hold_depth,
                c.duel_hold_budget_ms,
                c.duel_food_horizon
            ),
            (3, 7, 6)
        );
        assert_eq!(c.duel_food_weight, 1.5);
        assert!(!c.duel_fixed_cap);
        assert_eq!(send("DELETE", "").await.unwrap().status(), StatusCode::OK);
        assert_eq!(app.current().settings, base);
        assert_eq!(app.game("after".to_owned()).config.settings, *cfg);
    }

    #[test]
    fn phase_experiments_can_be_changed_independently() {
        let baseline = Settings::default();
        let patch = "[safety]\ntrio_depth = 3\n[squeeze]\nduel_pressure = 6.0\n[rollout_by_opponents.one]\ndepth = 7";
        let cfg = apply_revision(&baseline, patch).unwrap();
        assert_eq!(cfg.rollout_for(1).depth, 7);
        assert_eq!(cfg.rollout_for(2), baseline.rollout);
        assert_eq!(cfg.rollout_for(3), baseline.rollout);
        assert_eq!(cfg.safety.trio_depth, 3);
        assert_eq!(cfg.safety.duel_depth, 0);
        assert_eq!(cfg.safety.four_depth, 0);
        assert_eq!(cfg.squeeze.duel_pressure, 6.0);
        for invalid in [
            "[safety]\nduel_depth = 13",
            "[safety]\ntrio_depth = 5",
            "[safety]\nfour_depth = 4",
            "[squeeze]\nduel_pressure = -1.0",
            "[squeeze]\nduel_health = 101",
        ] {
            assert!(apply_revision(&baseline, invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn winning_search_is_independent_of_survival_search() {
        let base = Settings::default();
        assert_eq!(base.safety.duel_win_depth, 0);
        let enabled =
            apply_revision(&base, "[safety]\nduel_win_depth=9\nduel_win_budget_ms=12").unwrap();
        assert_eq!(enabled.safety.duel_win_depth, 9);
        assert_eq!(enabled.safety.duel_win_budget_ms, 12);
        assert_eq!(enabled.safety.duel_depth, 0);
        for invalid in [
            "duel_win_depth=13",
            "duel_win_budget_ms=0",
            "duel_win_budget_ms=501",
        ] {
            assert!(apply_revision(&base, &format!("[safety]\n{invalid}")).is_err());
        }
    }

    #[test]
    fn shorter_duel_search_requires_an_enabled_longer_search() {
        let base = Settings::default();
        let enabled =
            apply_revision(&base, "[safety]\nduel_depth=12\nduel_fallback_depth=5").unwrap();
        assert_eq!(enabled.safety.duel_fallback_depth, 5);
        assert_eq!(enabled.safety.trio_depth, base.safety.trio_depth);
        for depth in [0, 4, 5] {
            let patch = format!("[safety]\nduel_depth={depth}\nduel_fallback_depth=5");
            assert!(apply_revision(&base, &patch).is_err());
        }
    }

    #[test]
    fn growth_and_defense_can_be_tuned_without_restarting() {
        let base = Settings::default();
        let patch = "[eat]
trio_growth_penalty = 7.5
trio_lead_start = 3
trio_lead_limit = 9
trio_health_start = 35
trio_health_full = 75
[control]
duel_defense_range = 6
duel_defense_ratio = 1.25";
        let cfg = apply_revision(&base, patch).unwrap();
        assert_eq!(cfg.eat.trio_growth_penalty, 7.5);
        assert_eq!((cfg.eat.trio_lead_start, cfg.eat.trio_lead_limit), (3, 9));
        assert_eq!(
            (cfg.eat.trio_health_start, cfg.eat.trio_health_full),
            (35, 75)
        );
        assert_eq!(cfg.control.duel_defense_range, 6);
        assert_eq!(cfg.control.duel_defense_ratio, 1.25);
        assert_eq!(apply_revision(&base, "").unwrap(), base);
        for invalid in [
            "eat.trio_growth_penalty=-1",
            "eat.trio_lead_limit=2",
            "eat.trio_health_start=80",
            "eat.trio_health_full=101",
            "control.duel_defense_ratio=-1",
            "eat.trio_growth_penalty=nan",
        ] {
            assert!(apply_revision(&base, invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn access_settings_can_be_changed_independently() {
        let base = Settings::default();
        let exit = apply_revision(
            &base,
            "[control]
duel_exit_weight=40
duel_exit_horizon=7
duel_exit_radius=2",
        )
        .unwrap();
        assert_eq!(exit.control.duel_exit_weight, 40.0);
        assert_eq!(exit.control.duel_exit_horizon, 7);
        assert_eq!(exit.control.duel_exit_radius, 2);
        assert_eq!(exit.control.trio_supply_weight, 0.0);
        let supply = apply_revision(
            &base,
            "[control]
trio_supply_weight=32
trio_supply_health=27
trio_supply_lag=4",
        )
        .unwrap();
        assert_eq!(supply.control.trio_supply_weight, 32.0);
        assert_eq!(supply.control.trio_supply_health, 27);
        assert_eq!(supply.control.trio_supply_lag, 4);
        assert_eq!(supply.control.duel_exit_weight, 0.0);
        for invalid in [
            "duel_exit_weight=-1",
            "duel_exit_horizon=0",
            "duel_exit_radius=6",
            "trio_supply_weight=nan",
            "trio_supply_health=101",
            "trio_supply_lag=0",
        ] {
            assert!(
                apply_revision(&base, &format!("control.{invalid}")).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn patch_inherits_startup_values_and_rejects_invalid_settings() {
        let mut baseline = Settings::default();
        baseline.team.names = vec!["partner".into()];
        baseline.eat.health_margin = 17;
        let settings = apply_revision(&baseline, "[eat]\nlength_lead = 3").unwrap();
        assert_eq!(settings.eat.length_lead, 3);
        assert_eq!(settings.eat.health_margin, 17);
        assert_eq!(settings.team, baseline.team);
        assert!(apply_revision(&baseline, "[eat]\nunknown = 3").is_err());
        assert!(apply_revision(&baseline, "[time]\nbudget_percent = 100").is_err());
        assert!(apply_revision(&baseline, "[record]\ngames_dir = 'other'").is_err());
        assert!(apply_revision(&baseline, "[monitor]\npassword = 'other'").is_err());
    }

    #[tokio::test]
    async fn revisions_apply_to_new_games_and_retries_reuse_the_revision() {
        let baseline = Settings::default();
        let directory = tempfile::tempdir().unwrap();
        let appearance =
            crate::appearance::AppearanceStore::load_file(directory.path().join("appearance.toml"))
                .await;
        let app = AppState::with_appearance(baseline.clone(), appearance).unwrap();
        let first = app.game("first/snake".into());
        let changed = apply_revision(&baseline, "[eat]\nlength_lead = 3").unwrap();
        for _ in 0..2 {
            let config = app.activate(Configuration::new(changed.clone()).unwrap());
            assert_eq!(config.revision, 1);
        }
        assert_eq!(app.game("first/snake".into()).config.revision, 0);
        assert_eq!(app.game("second/snake".into()).config.revision, 1);
        assert_eq!(
            app.activate(Configuration::new(baseline).unwrap()).revision,
            2
        );
        assert_eq!(app.finish_game("second/snake").config.revision, 1);
        assert_eq!(app.game("third/snake".into()).config.revision, 2);
        assert_eq!(first.config.revision, 0);
    }
}
