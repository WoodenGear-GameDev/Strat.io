//! Состояние единственной игровой ноды (`heartbeat`) и выпуск подписанного `join_token`.
//! Опирается на docs/network_and_meta.md §2, §4–§5:
//! - `POST /internal/heartbeat` принимает `players_online` и проверяет `x-internal-secret`;
//! - `POST /api/join` проверяет cookie-сессию (или берёт гостевой ник без записи в БД),
//!   убеждается в живости ноды (`<= 15` с) и наличии мест, затем подписывает `JoinToken` (`HS256`, `60` с).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::sync::RwLock;

use crate::{auth, db};

/// Адрес WebSocket игровой ноды по умолчанию для локальной разработки.
const DEFAULT_GAME_WS_URL: &str = "ws://127.0.0.1:8081/ws";
/// Лимит игроков на единственной ноде по умолчанию.
const DEFAULT_MAX_PLAYERS: u32 = 50;
/// Максимальный возраст последнего `heartbeat`, при котором нода считается живой.
const HEARTBEAT_TIMEOUT_SECS: u64 = 15;
/// Срок жизни подписанного `join_token` в секундах.
const JOIN_TOKEN_TTL_SECS: u64 = 60;
/// Допустимая длина гостевого ника (в символах).
const NICKNAME_MIN_LEN: usize = 2;
const NICKNAME_MAX_LEN: usize = 24;
/// Гостевой ник по умолчанию, если клиент не передал имя.
const DEFAULT_GUEST_NICKNAME: &str = "Guest";
/// Имя заголовка для межсерверной авторизации внутренних маршрутов.
const INTERNAL_SECRET_HEADER: &str = "x-internal-secret";
/// Идентификатор единственной игровой комнаты на старте.
const DEFAULT_ROOM_ID: u32 = 0;

/// Временный секрет только для локальной debug-сборки, если `INTERNAL_SECRET` не задан.
#[cfg(debug_assertions)]
const DEFAULT_DEV_SECRET: &str = "stratio-dev-internal-secret";

/// Текущее состояние единственной игровой ноды в оперативной памяти.
struct NodeStatus {
    players_online: u32,
    last_heartbeat_at: Option<Instant>,
}

/// Общее состояние обработчиков матчмейкинга и внутреннего heartbeat.
struct MatchmakingState {
    pool: SqlitePool,
    node: RwLock<NodeStatus>,
    ws_url: String,
    max_players: u32,
    internal_secret: String,
}

/// Входное тело для `POST /internal/heartbeat` от игровой ноды `stratio-game`.
#[derive(Deserialize)]
struct HeartbeatPayload {
    players_online: u32,
}

/// Входное тело для `POST /internal/match-result` от игровой ноды `stratio-game`.
#[derive(Deserialize)]
struct MatchResultPayload {
    account_id: i64,
    score: i64,
    survival_sec: i64,
    kills: i64,
    buildings_destroyed: i64,
}

/// Входное тело для `POST /api/join` (для гостя можно передать `nickname`).
#[derive(Deserialize, Default)]
struct JoinPayload {
    nickname: Option<String>,
}

/// Полезная нагрузка подписанного JWT-токена, который клиент предъявит `stratio-game`.
#[derive(Serialize)]
struct JoinTokenClaims {
    account_id: Option<i64>,
    nickname: String,
    room_id: u32,
    exp: u64,
}

/// Успешный ответ `POST /api/join` с адресом WebSocket и подписанным токеном.
#[derive(Serialize)]
struct JoinResponse {
    ws_url: String,
    join_token: String,
}

/// Компактный JSON-ответ об ошибке для маршрутов матчмейкинга.
#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

/// Инициализирует состояние единственной игровой ноды и возвращает роутер матчмейкинга.
pub fn router(pool: SqlitePool) -> Router {
    let ws_url = std::env::var("GAME_WS_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_GAME_WS_URL.to_string());

    let max_players = std::env::var("MAX_PLAYERS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|&count| count > 0)
        .unwrap_or(DEFAULT_MAX_PLAYERS);

    let state = Arc::new(MatchmakingState {
        pool,
        node: RwLock::new(NodeStatus {
            players_online: 0,
            last_heartbeat_at: None,
        }),
        ws_url,
        max_players,
        internal_secret: load_internal_secret(),
    });

    Router::new()
        .route("/internal/heartbeat", post(heartbeat_handler))
        .route("/internal/match-result", post(match_result_handler))
        .route("/api/join", post(join_handler))
        .with_state(state)
}

/// `POST /internal/heartbeat` — принимает пульс от `stratio-game` и обновляет онлайн ноды.
async fn heartbeat_handler(
    State(state): State<Arc<MatchmakingState>>,
    headers: HeaderMap,
    Json(payload): Json<HeartbeatPayload>,
) -> Response {
    if let Err(err_resp) = verify_internal_secret(&headers, &state.internal_secret) {
        return err_resp;
    }

    let mut node = state.node.write().await;
    node.players_online = payload.players_online;
    node.last_heartbeat_at = Some(Instant::now());

    StatusCode::NO_CONTENT.into_response()
}

/// `POST /internal/match-result` — сохраняет итоги матча авторизованного игрока в транзакции SQLite.
async fn match_result_handler(
    State(state): State<Arc<MatchmakingState>>,
    headers: HeaderMap,
    Json(payload): Json<MatchResultPayload>,
) -> Response {
    if let Err(err_resp) = verify_internal_secret(&headers, &state.internal_secret) {
        return err_resp;
    }

    if payload.account_id <= 0
        || payload.score < 0
        || payload.survival_sec < 0
        || payload.kills < 0
        || payload.buildings_destroyed < 0
    {
        return error_response(StatusCode::BAD_REQUEST, "некорректные показатели матча");
    }

    let ended_at = current_unix_secs() as i64;
    match db::record_match_result(
        &state.pool,
        payload.account_id,
        payload.score,
        payload.survival_sec,
        payload.kills,
        payload.buildings_destroyed,
        ended_at,
    )
    .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error_response(StatusCode::NOT_FOUND, "аккаунт не найден"),
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при сохранении итогов матча");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка")
        }
    }
}

/// `POST /api/join` — определяет игрока (аккаунт или гость), проверяет ноду и выдаёт `join_token`.
async fn join_handler(
    State(state): State<Arc<MatchmakingState>>,
    headers: HeaderMap,
    payload: Option<Json<JoinPayload>>,
) -> Response {
    // 1. Определяем личность игрока: сначала проверяем cookie-сессию, иначе берём гостевой ник.
    let (account_id, nickname) = match resolve_player(&state.pool, &headers, payload).await {
        Ok(identity) => identity,
        Err(err_resp) => return err_resp,
    };

    // 2. Проверяем, что игровая нода жива (heartbeat <= 15 с) и не переполнена.
    {
        let node = state.node.read().await;
        let is_alive = node
            .last_heartbeat_at
            .is_some_and(|seen| seen.elapsed() <= Duration::from_secs(HEARTBEAT_TIMEOUT_SECS));

        if !is_alive {
            return error_response(StatusCode::SERVICE_UNAVAILABLE, "игровая нода недоступна");
        }
        if node.players_online >= state.max_players {
            return error_response(StatusCode::CONFLICT, "игровая комната переполнена");
        }
    }

    // 3. Подписываем короткоживущий `JoinToken` (`HS256`, TTL 60 с) общим секретом.
    let claims = JoinTokenClaims {
        account_id,
        nickname,
        room_id: DEFAULT_ROOM_ID,
        exp: current_unix_secs() + JOIN_TOKEN_TTL_SECS,
    };

    let Ok(join_token) = jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(state.internal_secret.as_bytes()),
    ) else {
        tracing::error!("не удалось подписать join_token");
        return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
    };

    (
        StatusCode::OK,
        Json(JoinResponse {
            ws_url: state.ws_url.clone(),
            join_token,
        }),
    )
        .into_response()
}

/// Возвращает `(Some(account_id), username)` для авторизованного игрока или `(None, nickname)` для гостя.
async fn resolve_player(
    pool: &SqlitePool,
    headers: &HeaderMap,
    payload: Option<Json<JoinPayload>>,
) -> Result<(Option<i64>, String), Response> {
    if let Some(session_id) = auth::extract_session_cookie(headers) {
        match db::find_account_by_session(pool, &session_id).await {
            Ok(Some(profile)) => return Ok((Some(profile.id), profile.username)),
            Ok(None) => {}
            Err(err) => {
                tracing::error!(error = %err, "ошибка SQLite при проверке сессии в /api/join");
                return Err(error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "внутренняя ошибка",
                ));
            }
        }
    }

    let raw_nickname = payload.and_then(|Json(body)| body.nickname);
    let trimmed = raw_nickname.as_deref().map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return Ok((None, DEFAULT_GUEST_NICKNAME.to_string()));
    }

    let len = trimmed.chars().count();
    if !(NICKNAME_MIN_LEN..=NICKNAME_MAX_LEN).contains(&len) {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            "никнейм должен быть от 2 до 24 символов",
        ));
    }

    Ok((None, trimmed.to_string()))
}

/// Загружает `INTERNAL_SECRET` (в debug допускает дефолт с предупреждением).
#[cfg(debug_assertions)]
fn load_internal_secret() -> String {
    match std::env::var("INTERNAL_SECRET") {
        Ok(secret) if !secret.trim().is_empty() => secret,
        _ => {
            tracing::warn!(
                "INTERNAL_SECRET не задан — используется небезопасный dev-секрет (только для debug)"
            );
            DEFAULT_DEV_SECRET.to_string()
        }
    }
}

/// Загружает `INTERNAL_SECRET` (в release-сборке переменная окружения обязательна).
#[cfg(not(debug_assertions))]
fn load_internal_secret() -> String {
    std::env::var("INTERNAL_SECRET")
        .ok()
        .filter(|secret| !secret.trim().is_empty())
        .expect("INTERNAL_SECRET обязателен в release-сборке")
}

/// Текущее время Unix в секундах для вычисления `exp` токена.
fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Проверяет заголовок `x-internal-secret` для межсерверных маршрутов `/internal/*`.
fn verify_internal_secret(headers: &HeaderMap, expected: &str) -> Result<(), Response> {
    let provided = headers
        .get(INTERNAL_SECRET_HEADER)
        .and_then(|value| value.to_str().ok());

    if provided != Some(expected) {
        return Err(error_response(
            StatusCode::UNAUTHORIZED,
            "неверный внутренний секрет",
        ));
    }

    Ok(())
}

/// Собирает компактный JSON-ответ с HTTP-статусом ошибки.
fn error_response(status: StatusCode, error: &'static str) -> Response {
    (status, Json(ErrorBody { error })).into_response()
}
