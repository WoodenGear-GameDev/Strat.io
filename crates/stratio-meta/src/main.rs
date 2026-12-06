//! Control Plane сервер `stratio-meta`.
//!
//! Отвечает за учётные записи игроков, выдачу и проверку JWT-сессий,
//! хранение статистики и истории матчей в SQLite (WAL), а также глобальный лидерборд.

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{FromRow, SqlitePool};
use std::net::SocketAddr;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use stratio_protocol::api::{
    AuthResponse, LeaderboardRow, LoginReq, MatchResultRow, ProfileResponse, PublicUser,
    RegisterReq, UserStatsRow,
};
use tower_http::cors::CorsLayer;
use tracing::{error, info, warn};

/// Срок действия пользовательского JWT-токена (7 суток в секундах).
const JWT_TTL_SECS: i64 = 7 * 24 * 3600;

/// Максимальное число последних матчей, возвращаемых в профиле игрока.
const RECENT_MATCHES_LIMIT: i64 = 10;

/// Общее состояние HTTP-приложения, передаваемое во все обработчики Axum.
#[derive(Clone)]
struct AppState {
    pool: SqlitePool,
    jwt_secret: String,
}

/// Полезная нагрузка пользовательского JWT-токена сессии.
#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: i64,
    username: String,
    skin_id: i64,
    exp: usize,
}

/// Параметры запроса таблицы лидеров (`GET /api/leaderboard`).
#[derive(Debug, Deserialize)]
struct LeaderboardQuery {
    sort: Option<String>,
    limit: Option<i64>,
}

/// Единый тип ошибки HTTP API с безопасным сообщением для клиента.
struct ApiError {
    status: StatusCode,
    message: &'static str,
}

impl ApiError {
    fn new(status: StatusCode, message: &'static str) -> Self {
        Self { status, message }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({ "error": self.message })),
        )
            .into_response()
    }
}

/// Логирует ошибку БД на сервере и возвращает клиенту обезличенный ответ 500.
fn db_error(context: &str, err: sqlx::Error) -> ApiError {
    error!(%err, context, "ошибка запроса к SQLite");
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Внутренняя ошибка БД")
}

/// Внутренняя проекция строки `users` для маппинга из `sqlx::FromRow` в `PublicUser`.
#[derive(FromRow)]
struct DbPublicUser {
    id: i64,
    username: String,
    selected_skin_id: i64,
    created_at: i64,
}

impl From<DbPublicUser> for PublicUser {
    fn from(row: DbPublicUser) -> Self {
        Self {
            id: row.id,
            username: row.username,
            selected_skin_id: row.selected_skin_id,
            created_at: row.created_at,
        }
    }
}

/// Внутренняя проекция строки `users` с хэшем пароля для проверки при входе.
#[derive(FromRow)]
struct DbUserAuthRow {
    id: i64,
    username: String,
    password_hash: Option<String>,
    selected_skin_id: i64,
    created_at: i64,
}

/// Внутренняя проекция строки `user_stats` для маппинга в `UserStatsRow`.
#[derive(FromRow)]
struct DbUserStatsRow {
    games_played: i64,
    best_score: i64,
    total_score: i64,
    total_kills: i64,
    total_buildings_destroyed: i64,
    total_survival_sec: i64,
}

impl From<DbUserStatsRow> for UserStatsRow {
    fn from(row: DbUserStatsRow) -> Self {
        Self {
            games_played: row.games_played,
            best_score: row.best_score,
            total_score: row.total_score,
            total_kills: row.total_kills,
            total_buildings_destroyed: row.total_buildings_destroyed,
            total_survival_sec: row.total_survival_sec,
        }
    }
}

/// Внутренняя проекция строки `match_results` для маппинга в `MatchResultRow`.
#[derive(FromRow)]
struct DbMatchResultRow {
    id: i64,
    mode: String,
    score: i64,
    kills: i64,
    buildings_destroyed: i64,
    survival_sec: i64,
    finished_at: i64,
}

impl From<DbMatchResultRow> for MatchResultRow {
    fn from(row: DbMatchResultRow) -> Self {
        Self {
            id: row.id,
            mode: row.mode,
            score: row.score,
            kills: row.kills,
            buildings_destroyed: row.buildings_destroyed,
            survival_sec: row.survival_sec,
            finished_at: row.finished_at,
        }
    }
}

/// Внутренняя проекция строки лидерборда для маппинга в `LeaderboardRow`.
#[derive(FromRow)]
struct DbLeaderboardRow {
    username: String,
    selected_skin_id: i64,
    games_played: i64,
    best_score: i64,
    total_score: i64,
    total_kills: i64,
}

impl From<DbLeaderboardRow> for LeaderboardRow {
    fn from(row: DbLeaderboardRow) -> Self {
        Self {
            username: row.username,
            selected_skin_id: row.selected_skin_id,
            games_played: row.games_played,
            best_score: row.best_score,
            total_score: row.total_score,
            total_kills: row.total_kills,
        }
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "stratio_meta=info".into()),
        )
        .init();

    if let Err(err) = run().await {
        error!(%err, "критическая ошибка запуска stratio-meta");
        std::process::exit(1);
    }
}

/// Инициализирует конфигурацию, пул SQLite, применяет миграции и запускает HTTP-сервер.
async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let database_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "sqlite://stratio.db?mode=rwc".to_string());
    let addr_str =
        std::env::var("META_SERVER_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_string());
    let jwt_secret = load_jwt_secret()?;

    let pool = init_db(&database_url).await?;

    let state = AppState { pool, jwt_secret };

    let app = Router::new()
        .route("/health", get(health))
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/me", get(auth_me))
        .route("/api/users/{username}", get(get_user_profile))
        .route("/api/leaderboard", get(get_leaderboard))
        .layer(CorsLayer::permissive())
        .with_state(state);

    let addr: SocketAddr = addr_str.parse()?;
    info!("stratio-meta listening on {addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

/// Читает `JWT_SECRET` из окружения.
///
/// В release-сборке без явного флага `DEV_OPEN_AUTH=1` отсутствие секрета запрещено,
/// чтобы в продакшене случайно не использовался предсказуемый дефолтный ключ.
fn load_jwt_secret() -> Result<String, Box<dyn std::error::Error>> {
    if let Ok(secret) = std::env::var("JWT_SECRET")
        && !secret.trim().is_empty()
    {
        return Ok(secret);
    }

    let dev_open_auth = std::env::var("DEV_OPEN_AUTH").as_deref() == Ok("1");
    if cfg!(debug_assertions) || dev_open_auth {
        warn!("JWT_SECRET не задан — используется dev-ключ (допустимо только для локальной разработки)");
        return Ok("stratio-dev-jwt-secret".to_string());
    }

    Err("JWT_SECRET должен быть задан в release-сборке (или явно разрешён через DEV_OPEN_AUTH=1)".into())
}

/// Настраивает SQLite (`WAL`, `NORMAL`, `busy_timeout`, `foreign_keys = ON`) и запускает миграции.
///
/// Параметры применяются через `SqliteConnectOptions`, чтобы действовать на каждое
/// новое соединение в пуле, а не только на одно стартовое.
async fn init_db(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    let connect_opts = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(connect_opts)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

/// Возвращает текущее время в секундах с начала эпохи Unix.
fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Выпускает подписанный JWT-токен для авторизованного пользователя.
fn issue_token(secret: &str, user_id: i64, username: &str, skin_id: i64) -> Result<String, ApiError> {
    let exp = usize::try_from(now_unix() + JWT_TTL_SECS)
        .map_err(|_| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Ошибка расчёта срока токена"))?;
    let claims = Claims {
        sub: user_id,
        username: username.to_string(),
        skin_id,
        exp,
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|err| {
        error!(%err, "не удалось подписать JWT");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Ошибка генерации токена")
    })
}

/// Извлекает и проверяет `Authorization: Bearer <token>` из заголовков запроса.
fn verify_bearer(headers: &HeaderMap, secret: &str) -> Result<Claims, ApiError> {
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = auth
        .strip_prefix("Bearer ")
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Требуется авторизация"))?;
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::default(),
    )
    .map_err(|_| ApiError::new(StatusCode::UNAUTHORIZED, "Недействительный токен"))?;
    Ok(data.claims)
}

/// Хэширует пароль алгоритмом Argon2id в отдельном blocking-потоке, не блокируя Tokio runtime.
async fn hash_password_blocking(password: String) -> Result<String, ApiError> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(|err| {
        error!(%err, "паника в задаче хэширования пароля");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Ошибка хэширования пароля")
    })?
    .map_err(|err| {
        error!(%err, "ошибка Argon2 при хэшировании");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Ошибка хэширования пароля")
    })
}

/// Проверяет пароль по сохранённому Argon2-хэшу в отдельном blocking-потоке.
async fn verify_password_blocking(password: String, stored_hash: String) -> Result<bool, ApiError> {
    tokio::task::spawn_blocking(move || {
        let parsed_hash = PasswordHash::new(&stored_hash).map_err(|err| {
            error!(%err, "повреждённый формат хэша пароля в БД");
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Повреждён хэш пароля")
        })?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok())
    })
    .await
    .map_err(|err| {
        error!(%err, "паника в задаче проверки пароля");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "Ошибка проверки пароля")
    })?
}

/// Загружает статистику и последние матчи пользователя для формирования `ProfileResponse`.
async fn load_profile(pool: &SqlitePool, user: PublicUser) -> Result<ProfileResponse, ApiError> {
    let stats = sqlx::query_as::<_, DbUserStatsRow>(
        "SELECT games_played, best_score, total_score, total_kills, total_buildings_destroyed, total_survival_sec \
         FROM user_stats WHERE user_id = ?",
    )
    .bind(user.id)
    .fetch_optional(pool)
    .await
    .map_err(|err| db_error("load_profile.stats", err))?
    .map(UserStatsRow::from);

    let recent_matches = sqlx::query_as::<_, DbMatchResultRow>(
        "SELECT id, mode, score, kills, buildings_destroyed, survival_sec, finished_at \
         FROM match_results WHERE user_id = ? \
         ORDER BY finished_at DESC, id DESC LIMIT ?",
    )
    .bind(user.id)
    .bind(RECENT_MATCHES_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|err| db_error("load_profile.recent_matches", err))?
    .into_iter()
    .map(MatchResultRow::from)
    .collect();

    Ok(ProfileResponse {
        user,
        stats,
        recent_matches,
    })
}

/// Проверка живости сервиса для балансировщика и Docker healthcheck (`GET /health`).
async fn health() -> &'static str {
    "ok"
}

/// Регистрация нового пользователя (`POST /api/auth/register`).
async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> Result<Json<AuthResponse>, ApiError> {
    let email = req.email.trim().to_lowercase();
    let username = req.username.trim().to_string();

    if !email.contains('@') || email.len() < 5 {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Некорректный email"));
    }
    let username_chars = username.chars().count();
    if !(2..=24).contains(&username_chars) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Ник должен быть от 2 до 24 символов",
        ));
    }
    if req.password.len() < 6 {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Пароль должен быть не короче 6 символов",
        ));
    }

    let hash = hash_password_blocking(req.password).await?;
    let created_at = now_unix();

    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|err| db_error("register.begin", err))?;

    let insert_res = sqlx::query(
        "INSERT INTO users (username, email, password_hash, selected_skin_id, created_at) VALUES (?, ?, ?, 0, ?)",
    )
    .bind(&username)
    .bind(&email)
    .bind(&hash)
    .bind(created_at)
    .execute(&mut *tx)
    .await;

    let user_id = match insert_res {
        Ok(res) => res.last_insert_rowid(),
        Err(err) => {
            if let sqlx::Error::Database(db_err) = &err
                && db_err.is_unique_violation()
            {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "Email или ник уже заняты",
                ));
            }
            return Err(db_error("register.insert_user", err));
        }
    };

    sqlx::query("INSERT INTO user_stats (user_id) VALUES (?)")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(|err| db_error("register.insert_stats", err))?;

    tx.commit()
        .await
        .map_err(|err| db_error("register.commit", err))?;

    let token = issue_token(&state.jwt_secret, user_id, &username, 0)?;
    let user = PublicUser {
        id: user_id,
        username,
        selected_skin_id: 0,
        created_at,
    };

    Ok(Json(AuthResponse { token, user }))
}

/// Вход в существующий аккаунт по email и паролю (`POST /api/auth/login`).
async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginReq>,
) -> Result<Json<AuthResponse>, ApiError> {
    let email = req.email.trim().to_lowercase();

    let user = sqlx::query_as::<_, DbUserAuthRow>(
        "SELECT id, username, password_hash, selected_skin_id, created_at FROM users WHERE email = ?",
    )
    .bind(&email)
    .fetch_optional(&state.pool)
    .await
    .map_err(|err| db_error("login.select_user", err))?
    .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Неверный email или пароль"))?;

    let stored_hash = user
        .password_hash
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "Вход по паролю недоступен"))?;

    if !verify_password_blocking(req.password, stored_hash).await? {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Неверный email или пароль",
        ));
    }

    let token = issue_token(
        &state.jwt_secret,
        user.id,
        &user.username,
        user.selected_skin_id,
    )?;

    let public_user = PublicUser {
        id: user.id,
        username: user.username,
        selected_skin_id: user.selected_skin_id,
        created_at: user.created_at,
    };

    Ok(Json(AuthResponse {
        token,
        user: public_user,
    }))
}

/// Возвращает профиль и статистику текущего авторизованного игрока (`GET /api/auth/me`).
async fn auth_me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ProfileResponse>, ApiError> {
    let claims = verify_bearer(&headers, &state.jwt_secret)?;

    let user = sqlx::query_as::<_, DbPublicUser>(
        "SELECT id, username, selected_skin_id, created_at FROM users WHERE id = ?",
    )
    .bind(claims.sub)
    .fetch_optional(&state.pool)
    .await
    .map_err(|err| db_error("auth_me.select_user", err))?
    .map(PublicUser::from)
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Пользователь не найден"))?;

    let profile = load_profile(&state.pool, user).await?;
    Ok(Json(profile))
}

/// Возвращает публичный профиль игрока, статистику и последние матчи (`GET /api/users/{username}`).
async fn get_user_profile(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<Json<ProfileResponse>, ApiError> {
    let user = sqlx::query_as::<_, DbPublicUser>(
        "SELECT id, username, selected_skin_id, created_at FROM users WHERE username = ?",
    )
    .bind(username.trim())
    .fetch_optional(&state.pool)
    .await
    .map_err(|err| db_error("get_user_profile.select_user", err))?
    .map(PublicUser::from)
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Игрок не найден"))?;

    let profile = load_profile(&state.pool, user).await?;
    Ok(Json(profile))
}

/// Возвращает глобальный рейтинг игроков (`GET /api/leaderboard`).
async fn get_leaderboard(
    State(state): State<AppState>,
    Query(query): Query<LeaderboardQuery>,
) -> Result<Json<Vec<LeaderboardRow>>, ApiError> {
    let order_col = match query.sort.as_deref() {
        Some("total_kills") => "s.total_kills",
        Some("total_score") => "s.total_score",
        _ => "s.best_score",
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 100);

    let sql = format!(
        "SELECT u.username, u.selected_skin_id, s.games_played, s.best_score, s.total_score, s.total_kills \
         FROM user_stats s JOIN users u ON u.id = s.user_id \
         ORDER BY {order_col} DESC, s.best_score DESC LIMIT ?"
    );

    let rows = sqlx::query_as::<_, DbLeaderboardRow>(&sql)
        .bind(limit)
        .fetch_all(&state.pool)
        .await
        .map_err(|err| db_error("get_leaderboard.select", err))?
        .into_iter()
        .map(LeaderboardRow::from)
        .collect();

    Ok(Json(rows))
}
