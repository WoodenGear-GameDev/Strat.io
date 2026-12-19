//! Глобальные лидерборды `GET /api/leaderboards` (`stratio-meta`).
//! Опирается на docs/network_and_meta.md §4:
//! - метрики: `best_score` | `total_kills` | `best_survival`;
//! - периоды: `all` (индексный `SELECT` по `accounts`), `week` (`7` дней) и `day` (`24` часа) по `matches`;
//! - максимум `50` записей, без in-memory кеша и без `COUNT`-запросов позиции.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::db::{self, LeaderboardMetric};

/// Максимальное число строк в одном ответе глобального лидерборда.
const LEADERBOARD_LIMIT: i64 = 50;
/// Длительность суток и недели в секундах для фильтрации таблицы `matches`.
const DAY_SECS: i64 = 24 * 60 * 60;
const WEEK_SECS: i64 = 7 * DAY_SECS;

/// Период расчёта глобального лидерборда.
#[derive(Clone, Copy)]
enum LeaderboardPeriod {
    All,
    Week,
    Day,
}

/// Query-параметры для `GET /api/leaderboards?metric=...&period=...`.
#[derive(Deserialize)]
struct LeaderboardQuery {
    metric: Option<String>,
    period: Option<String>,
}

/// Одна строка глобального рейтинга в JSON-ответе.
#[derive(Serialize)]
struct LeaderboardEntry {
    rank: usize,
    account_id: i64,
    username: String,
    value: i64,
    games_played: i64,
}

/// Полный JSON-ответ `GET /api/leaderboards`.
#[derive(Serialize)]
struct LeaderboardResponse {
    metric: &'static str,
    period: &'static str,
    entries: Vec<LeaderboardEntry>,
}

/// Компактный JSON-ответ об ошибке для маршрута лидербордов.
#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

/// Собирает роутер глобальных лидербордов с общим пулом SQLite.
pub fn router(pool: SqlitePool) -> Router {
    Router::new()
        .route("/api/leaderboards", get(leaderboards_handler))
        .with_state(pool)
}

/// `GET /api/leaderboards` — возвращает Топ-50 игроков по выбранной метрике и периоду.
async fn leaderboards_handler(
    State(pool): State<SqlitePool>,
    Query(query): Query<LeaderboardQuery>,
) -> Response {
    let (metric, metric_name) = match parse_metric(query.metric.as_deref()) {
        Ok(parsed) => parsed,
        Err(err_resp) => return err_resp,
    };
    let (period, period_name) = match parse_period(query.period.as_deref()) {
        Ok(parsed) => parsed,
        Err(err_resp) => return err_resp,
    };

    let rows = match period {
        LeaderboardPeriod::All => db::fetch_leaderboard_all(&pool, metric, LEADERBOARD_LIMIT).await,
        LeaderboardPeriod::Week => {
            let since = current_unix_secs() - WEEK_SECS;
            db::fetch_leaderboard_since(&pool, metric, since, LEADERBOARD_LIMIT).await
        }
        LeaderboardPeriod::Day => {
            let since = current_unix_secs() - DAY_SECS;
            db::fetch_leaderboard_since(&pool, metric, since, LEADERBOARD_LIMIT).await
        }
    };

    let rows = match rows {
        Ok(rows) => rows,
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при чтении лидерборда");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    // Место в рейтинге (`1..=50`) определяется позицией в уже отсортированной выборке.
    let entries = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| LeaderboardEntry {
            rank: index + 1,
            account_id: row.account_id,
            username: row.username,
            value: row.value,
            games_played: row.games_played,
        })
        .collect();

    (
        StatusCode::OK,
        Json(LeaderboardResponse {
            metric: metric_name,
            period: period_name,
            entries,
        }),
    )
        .into_response()
}

/// Разбирает query-параметр `metric` (по умолчанию `best_score`).
fn parse_metric(raw: Option<&str>) -> Result<(LeaderboardMetric, &'static str), Response> {
    match raw.unwrap_or("best_score") {
        "best_score" => Ok((LeaderboardMetric::BestScore, "best_score")),
        "total_kills" => Ok((LeaderboardMetric::TotalKills, "total_kills")),
        "best_survival" => Ok((LeaderboardMetric::BestSurvival, "best_survival")),
        _ => Err(error_response(
            StatusCode::BAD_REQUEST,
            "неизвестная метрика: допустимы best_score, total_kills, best_survival",
        )),
    }
}

/// Разбирает query-параметр `period` (по умолчанию `all`).
fn parse_period(raw: Option<&str>) -> Result<(LeaderboardPeriod, &'static str), Response> {
    match raw.unwrap_or("all") {
        "all" => Ok((LeaderboardPeriod::All, "all")),
        "week" => Ok((LeaderboardPeriod::Week, "week")),
        "day" => Ok((LeaderboardPeriod::Day, "day")),
        _ => Err(error_response(
            StatusCode::BAD_REQUEST,
            "неизвестный период: допустимы all, week, day",
        )),
    }
}

/// Текущее время Unix в секундах для расчёта границ периода `day` / `week`.
fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Собирает компактный JSON-ответ с HTTP-статусом ошибки.
fn error_response(status: StatusCode, error: &'static str) -> Response {
    (status, Json(ErrorBody { error })).into_response()
}
