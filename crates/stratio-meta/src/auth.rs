//! Регистрация, вход, выход и профиль пользователя по cookie-сессии (`stratio-meta`).
//! Опирается на docs/network_and_meta.md §4–§5:
//! - учётные данные: только `username` + `password` (без `email`);
//! - хэширование паролей: `Argon2id` (`Argon2::default()`) строго в `tokio::task::spawn_blocking`;
//! - сессии: `HttpOnly; SameSite=Lax; Path=/` cookie `stratio_session` в таблице `sessions`.

use std::fmt::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::Argon2;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::db::{self, CreateAccountError};

/// Имя HttpOnly cookie для хранения идентификатора сессии.
const SESSION_COOKIE_NAME: &str = "stratio_session";
/// Время жизни сессии в секундах (30 дней).
const SESSION_TTL_SECS: i64 = 30 * 24 * 60 * 60;
/// Допустимая длина имени пользователя (в символах).
const USERNAME_MIN_LEN: usize = 2;
const USERNAME_MAX_LEN: usize = 24;
/// Минимальная длина пароля (в символах).
const PASSWORD_MIN_LEN: usize = 6;
/// Сколько последних матчей отдаём в профиле `GET /api/auth/me`.
const RECENT_MATCHES_LIMIT: i64 = 10;

/// Входное тело для `POST /api/auth/register` и `POST /api/auth/login`.
#[derive(Deserialize)]
struct AuthPayload {
    username: String,
    password: String,
}

/// Успешный ответ регистрации и входа.
#[derive(Serialize)]
struct AuthSuccessBody {
    id: i64,
    username: String,
}

/// Ответ `GET /api/auth/me`: плоский профиль игрока и его последние матчи.
#[derive(Serialize)]
struct MeResponse {
    #[serde(flatten)]
    profile: db::AccountProfile,
    recent_matches: Vec<db::RecentMatch>,
}

/// Единый формат JSON-ошибки для auth-маршрутов.
#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

/// Собирает роутер аутентификации с общим пулом SQLite.
pub fn router(pool: SqlitePool) -> Router {
    Router::new()
        .route("/api/auth/register", post(register_handler))
        .route("/api/auth/login", post(login_handler))
        .route("/api/auth/logout", post(logout_handler))
        .route("/api/auth/me", get(me_handler))
        .with_state(pool)
}

/// `POST /api/auth/register` — проверяет логин/пароль, создаёт аккаунт и выдаёт cookie-сессию.
async fn register_handler(
    State(pool): State<SqlitePool>,
    Json(payload): Json<AuthPayload>,
) -> Response {
    let username = payload.username.trim().to_string();
    let username_len = username.chars().count();
    if !(USERNAME_MIN_LEN..=USERNAME_MAX_LEN).contains(&username_len) {
        return error_response(
            StatusCode::BAD_REQUEST,
            "имя пользователя должно быть от 2 до 24 символов",
        );
    }
    if payload.password.chars().count() < PASSWORD_MIN_LEN {
        return error_response(
            StatusCode::BAD_REQUEST,
            "пароль должен содержать минимум 6 символов",
        );
    }

    let password_hash = match hash_password(payload.password).await {
        Ok(hash) => hash,
        Err(err) => {
            tracing::error!(error = err, "ошибка Argon2id при регистрации");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    let account_id = match db::create_account(&pool, &username, &password_hash).await {
        Ok(id) => id,
        Err(CreateAccountError::UsernameTaken) => {
            return error_response(StatusCode::CONFLICT, "имя пользователя уже занято");
        }
        Err(CreateAccountError::Db(err)) => {
            tracing::error!(error = %err, "ошибка SQLite при создании аккаунта");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    let cookie = match issue_session(&pool, account_id).await {
        Ok(cookie) => cookie,
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при создании сессии после регистрации");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    (
        StatusCode::CREATED,
        [(header::SET_COOKIE, cookie)],
        Json(AuthSuccessBody {
            id: account_id,
            username,
        }),
    )
        .into_response()
}

/// `POST /api/auth/login` — проверяет пароль через `Argon2id` и устанавливает cookie-сессию.
async fn login_handler(
    State(pool): State<SqlitePool>,
    Json(payload): Json<AuthPayload>,
) -> Response {
    let username = payload.username.trim().to_string();
    if username.is_empty() || payload.password.is_empty() {
        return error_response(StatusCode::UNAUTHORIZED, "неверный логин или пароль");
    }

    let account = match db::find_account_by_username(&pool, &username).await {
        Ok(Some(account)) => account,
        Ok(None) => return error_response(StatusCode::UNAUTHORIZED, "неверный логин или пароль"),
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при поиске аккаунта");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    if !verify_password(payload.password, account.password_hash).await {
        return error_response(StatusCode::UNAUTHORIZED, "неверный логин или пароль");
    }

    let cookie = match issue_session(&pool, account.id).await {
        Ok(cookie) => cookie,
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при создании сессии при входе");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    (
        StatusCode::OK,
        [(header::SET_COOKIE, cookie)],
        Json(AuthSuccessBody {
            id: account.id,
            username,
        }),
    )
        .into_response()
}

/// `POST /api/auth/logout` — удаляет сессию из SQLite (если cookie есть) и сбрасывает cookie.
async fn logout_handler(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Some(session_id) = extract_session_cookie(&headers)
        && let Err(err) = db::delete_session(&pool, &session_id).await
    {
        tracing::error!(error = %err, "ошибка SQLite при удалении сессии");
    }

    let expired_cookie = build_session_cookie("", 0);
    (StatusCode::OK, [(header::SET_COOKIE, expired_cookie)]).into_response()
}

/// `GET /api/auth/me` — по cookie `stratio_session` возвращает профиль + последние матчи или `401`.
async fn me_handler(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    let Some(session_id) = extract_session_cookie(&headers) else {
        return error_response(StatusCode::UNAUTHORIZED, "сессия отсутствует");
    };

    let profile = match db::find_account_by_session(&pool, &session_id).await {
        Ok(Some(profile)) => profile,
        Ok(None) => {
            return error_response(StatusCode::UNAUTHORIZED, "сессия недействительна или истекла");
        }
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при чтении профиля по сессии");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    let recent_matches = match db::find_recent_matches(&pool, profile.id, RECENT_MATCHES_LIMIT).await
    {
        Ok(matches) => matches,
        Err(err) => {
            tracing::error!(error = %err, "ошибка SQLite при чтении последних матчей");
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "внутренняя ошибка");
        }
    };

    (
        StatusCode::OK,
        Json(MeResponse {
            profile,
            recent_matches,
        }),
    )
        .into_response()
}

/// Хэширует пароль в пуле блокирующих потоков (`spawn_blocking`), чтобы не тормозить Tokio.
async fn hash_password(password: String) -> Result<String, &'static str> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|_| "ошибка хэширования пароля")
    })
    .await
    .map_err(|_| "ошибка фоновой задачи хэширования")?
}

/// Проверяет соответствие пароля хэшу в `spawn_blocking`. При любой ошибке возвращает `false`.
async fn verify_password(password: String, password_hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
        let Ok(parsed_hash) = PasswordHash::new(&password_hash) else {
            return false;
        };
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok()
    })
    .await
    .unwrap_or(false)
}

/// Генерирует криптостойкий 32-байтовый `session_id`, пишет сессию в БД и возвращает `Set-Cookie`.
async fn issue_session(pool: &SqlitePool, account_id: i64) -> Result<String, sqlx::Error> {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);

    // Переводим 32 случайных байта в 64 hex-символа без отдельной зависимости `hex`.
    let mut session_id = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut session_id, "{byte:02x}");
    }

    let expires_at = current_unix_secs() + SESSION_TTL_SECS;
    db::create_session(pool, &session_id, account_id, expires_at).await?;

    Ok(build_session_cookie(&session_id, SESSION_TTL_SECS))
}

/// Достаёт значение cookie `stratio_session` из заголовка `Cookie`.
pub(crate) fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    for header_value in headers.get_all(header::COOKIE) {
        let Ok(cookie_str) = header_value.to_str() else {
            continue;
        };
        for pair in cookie_str.split(';') {
            let trimmed = pair.trim();
            if let Some((name, value)) = trimmed.split_once('=')
                && name == SESSION_COOKIE_NAME
                && !value.is_empty()
            {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Формирует строку `Set-Cookie` с обязательными флагами `HttpOnly; SameSite=Lax; Path=/`.
fn build_session_cookie(value: &str, max_age: i64) -> String {
    format!("{SESSION_COOKIE_NAME}={value}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}")
}

/// Текущее время Unix в секундах (для вычисления `expires_at` и `exp`).
pub(crate) fn current_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Собирает компактный JSON-ответ с HTTP-статусом ошибки.
pub(crate) fn error_response(status: StatusCode, error: &'static str) -> Response {
    (status, Json(ErrorBody { error })).into_response()
}
