//! Control Plane сервер `stratio-meta`.
//!
//! Отвечает за учётные записи игроков, выдачу и проверку JWT-сессий,
//! хранение статистики и истории матчей в SQLite (WAL), а также глобальный лидерборд.

use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{FromRow, SqlitePool};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use stratio_protocol::api::{
    AuthResponse, HeartbeatReq, JoinTokenPayload, LeaderboardRow, LoginReq, MatchResultReq,
    MatchResultRow, MatchmakingJoinReq, MatchmakingJoinRes, ProfileResponse, PublicUser,
    RegisterReq, UserStatsRow,
};
use tokio::sync::RwLock;
use tower_http::cors::CorsLayer;
use tracing::{error, info, warn};

/// Срок действия пользовательского JWT-токена (7 суток в секундах).
const JWT_TTL_SECS: i64 = 7 * 24 * 3600;

/// Срок действия одноразового `join_token` для входа на игровую ноду (90 секунд).
const JOIN_TOKEN_TTL_SECS: i64 = 90;

/// Максимальный интервал между heartbeat-сигналами игровой ноды, после которого она считается неактивной.
const NODE_HEARTBEAT_TTL: Duration = Duration::from_secs(15);

/// Максимальное число последних матчей, возвращаемых в профиле игрока.
const RECENT_MATCHES_LIMIT: i64 = 10;

/// Потокобезопасный реестр активных игровых нод в памяти Control Plane.
type NodeRegistry = Arc<RwLock<HashMap<String, NodeEntry>>>;

/// Запись об активной игровой ноде `stratio-game` в реестре `stratio-meta`.
#[derive(Debug, Clone)]
struct NodeEntry {
    /// Уникальный идентификатор игровой ноды (например, `node-1`).
    node_id: String,
    /// Публичный WebSocket-путь ноды за обратным прокси (например, `/ws/node-1`).
    ws_path: String,
    /// Текущее число подключённых игроков по данным последнего heartbeat.
    players_count: u32,
    /// Текущее число активных комнат на ноде.
    rooms_count: u32,
    /// Монотонная метка времени последнего успешного heartbeat.
    last_heartbeat: Instant,
}

/// Общее состояние HTTP-приложения, передаваемое во все обработчики Axum.
#[derive(Clone)]
struct AppState {
    pool: SqlitePool,
    jwt_secret: String,
    /// Ключ для подписи HMAC-SHA256 токенов входа на игровую ноду (`join_token`).
    join_token_secret: String,
    /// Общий секрет для аутентификации межсервисных запросов от `stratio-game`.
    internal_secret: String,
    /// Опциональный базовый URL WebSocket (если клиент подключается не по относительному пути).
    public_ws_base_url: Option<String>,
    /// Реестр активных игровых нод, обновляемый через `POST /internal/heartbeat`.
    nodes: NodeRegistry,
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
    let jwt_secret = load_secret("JWT_SECRET", "stratio-dev-jwt-secret")?;
    let internal_secret = load_secret("INTERNAL_SECRET", "stratio-dev-internal-secret")?;
    let join_token_secret = load_join_token_secret(&jwt_secret);
    let public_ws_base_url = std::env::var("PUBLIC_WS_BASE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty());

    let pool = init_db(&database_url).await?;

    let state = AppState {
        pool,
        jwt_secret,
        join_token_secret,
        internal_secret,
        public_ws_base_url,
        nodes: Arc::new(RwLock::new(HashMap::new())),
    };

    let app = Router::new()
        .route("/health", get(health))
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/me", get(auth_me))
        .route("/api/users/{username}", get(get_user_profile))
        .route("/api/leaderboard", get(get_leaderboard))
        .route("/api/matchmaking/join", post(matchmaking_join))
        .route("/internal/heartbeat", post(internal_heartbeat))
        .route("/internal/match-result", post(internal_match_result))
        .layer(CorsLayer::permissive())
        .with_state(state);

    let addr: SocketAddr = addr_str.parse()?;
    info!("stratio-meta listening on {addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

/// Читает секретный ключ из переменной окружения `env_name`.
///
/// В release-сборке без явного флага `DEV_OPEN_AUTH=1` отсутствие секрета запрещено,
/// чтобы в продакшене случайно не использовался предсказуемый дефолтный ключ.
fn load_secret(env_name: &str, dev_default: &str) -> Result<String, Box<dyn std::error::Error>> {
    if let Ok(secret) = std::env::var(env_name)
        && !secret.trim().is_empty()
    {
        return Ok(secret);
    }

    let dev_open_auth = std::env::var("DEV_OPEN_AUTH").as_deref() == Ok("1");
    if cfg!(debug_assertions) || dev_open_auth {
        warn!(
            "{env_name} не задан — используется dev-ключ (допустимо только для локальной разработки)"
        );
        return Ok(dev_default.to_string());
    }

    Err(format!(
        "{env_name} должен быть задан в release-сборке (или явно разрешён через DEV_OPEN_AUTH=1)"
    )
    .into())
}

/// Определяет ключ для подписи `join_token`.
///
/// Если `JOIN_TOKEN_SECRET` не задан, используется уже провалидированный `JWT_SECRET`:
/// это позволяет не требовать лишний секрет при старте, сохраняя запрет на хардкод в release.
fn load_join_token_secret(jwt_secret: &str) -> String {
    match std::env::var("JOIN_TOKEN_SECRET") {
        Ok(secret) if !secret.trim().is_empty() => secret,
        _ => jwt_secret.to_string(),
    }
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

/// Сравнивает два байтовых среза за время, не зависящее от позиции первого различия.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Проверяет заголовок `x-internal-secret` для внутренних эндпоинтов между сервисами.
fn verify_internal_secret(headers: &HeaderMap, expected: &str) -> Result<(), ApiError> {
    let provided = headers
        .get("x-internal-secret")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(provided.as_bytes(), expected.as_bytes()) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "Доступ запрещён"));
    }
    Ok(())
}

/// Генерирует криптографически случайный гостевой идентификатор вида `guest:<hex>`.
fn generate_guest_id() -> String {
    let mut bytes = [0u8; 8];
    OsRng.fill_bytes(&mut bytes);
    format!("guest:{:016x}", u64::from_be_bytes(bytes))
}

/// Очищает и ограничивает гостевой никнейм (до 24 символов, без управляющих символов).
fn sanitize_nickname(raw: Option<&str>) -> String {
    let cleaned: String = raw
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(24)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Guest".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Подписывает `JoinTokenPayload` алгоритмом HMAC-SHA256 (HS256) для локальной проверки на игровой ноде.
fn issue_join_token(secret: &str, payload: &JoinTokenPayload) -> Result<String, ApiError> {
    encode(
        &Header::new(Algorithm::HS256),
        payload,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|err| {
        error!(%err, "не удалось подписать join_token");
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Ошибка генерации токена входа",
        )
    })
}

/// Формирует итоговый WebSocket URL для клиента из опционального базового URL и пути ноды.
fn resolve_ws_url(base_url: Option<&str>, ws_path: &str) -> String {
    if ws_path.starts_with("ws://") || ws_path.starts_with("wss://") {
        return ws_path.to_string();
    }
    match base_url {
        Some(base) => {
            let path = ws_path.strip_prefix('/').unwrap_or(ws_path);
            format!("{base}/{path}")
        }
        None => ws_path.to_string(),
    }
}

/// Принимает периодический heartbeat от игровой ноды (`POST /internal/heartbeat`).
///
/// Обновляет состояние ноды в реестре и удаляет устаревшие записи, не выходившие на связь дольше 15 секунд.
async fn internal_heartbeat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<HeartbeatReq>,
) -> Result<StatusCode, ApiError> {
    verify_internal_secret(&headers, &state.internal_secret)?;

    let node_id = req.node_id.trim();
    let ws_path = req.ws_path.trim();
    if node_id.is_empty() || ws_path.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "node_id и ws_path не должны быть пустыми",
        ));
    }

    let now = Instant::now();
    let mut nodes = state.nodes.write().await;
    nodes.retain(|_, entry| now.duration_since(entry.last_heartbeat) <= NODE_HEARTBEAT_TTL);
    nodes.insert(
        node_id.to_string(),
        NodeEntry {
            node_id: node_id.to_string(),
            ws_path: ws_path.to_string(),
            players_count: req.players_count,
            rooms_count: req.rooms_count,
            last_heartbeat: now,
        },
    );

    Ok(StatusCode::NO_CONTENT)
}

/// Подбирает живую игровую ноду и выдаёт подписанный `join_token` (`POST /api/matchmaking/join`).
async fn matchmaking_join(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<MatchmakingJoinReq>,
) -> Result<Json<MatchmakingJoinRes>, ApiError> {
    let (player_id, nickname) = if headers.contains_key(axum::http::header::AUTHORIZATION) {
        let claims = verify_bearer(&headers, &state.jwt_secret)?;
        (format!("user:{}", claims.sub), claims.username)
    } else {
        (
            generate_guest_id(),
            sanitize_nickname(req.nickname.as_deref()),
        )
    };

    let mode = req
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("ffa");

    let selected_ws_path = {
        let now = Instant::now();
        let nodes = state.nodes.read().await;
        nodes
            .values()
            .filter(|entry| now.duration_since(entry.last_heartbeat) <= NODE_HEARTBEAT_TTL)
            .min_by(|a, b| {
                (a.players_count, a.rooms_count, &a.node_id)
                    .cmp(&(b.players_count, b.rooms_count, &b.node_id))
            })
            .map(|entry| entry.ws_path.clone())
    }
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "Нет доступных игровых серверов",
        )
    })?;

    let payload = JoinTokenPayload {
        player_id,
        nickname,
        room_id: format!("{mode}-main"),
        exp: now_unix() + JOIN_TOKEN_TTL_SECS,
    };

    let join_token = issue_join_token(&state.join_token_secret, &payload)?;
    let ws_url = resolve_ws_url(state.public_ws_base_url.as_deref(), &selected_ws_path);

    Ok(Json(MatchmakingJoinRes { ws_url, join_token }))
}

/// Принимает и сохраняет итоги завершённого матча от игровой ноды (`POST /internal/match-result`).
///
/// Выполняет вставку в `match_results` и обновление `user_stats` в одной SQLite-транзакции.
async fn internal_match_result(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<MatchResultReq>,
) -> Result<StatusCode, ApiError> {
    verify_internal_secret(&headers, &state.internal_secret)?;

    let mode = req.mode.trim();
    if req.user_id <= 0
        || mode.is_empty()
        || req.score < 0
        || req.kills < 0
        || req.buildings_destroyed < 0
        || req.survival_sec < 0
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Некорректные параметры результата матча",
        ));
    }

    let finished_at = now_unix();
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|err| db_error("match_result.begin", err))?;

    let insert_res = sqlx::query(
        "INSERT INTO match_results (user_id, mode, score, kills, buildings_destroyed, survival_sec, finished_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(req.user_id)
    .bind(mode)
    .bind(req.score)
    .bind(req.kills)
    .bind(req.buildings_destroyed)
    .bind(req.survival_sec)
    .bind(finished_at)
    .execute(&mut *tx)
    .await;

    if let Err(err) = insert_res {
        if let sqlx::Error::Database(db_err) = &err
            && db_err.is_foreign_key_violation()
        {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "Пользователь не найден",
            ));
        }
        return Err(db_error("match_result.insert", err));
    }

    let update_res = sqlx::query(
        "UPDATE user_stats SET \
         games_played = games_played + 1, \
         best_score = MAX(best_score, ?), \
         total_score = total_score + ?, \
         total_kills = total_kills + ?, \
         total_buildings_destroyed = total_buildings_destroyed + ?, \
         total_survival_sec = total_survival_sec + ? \
         WHERE user_id = ?",
    )
    .bind(req.score)
    .bind(req.score)
    .bind(req.kills)
    .bind(req.buildings_destroyed)
    .bind(req.survival_sec)
    .bind(req.user_id)
    .execute(&mut *tx)
    .await
    .map_err(|err| db_error("match_result.update_stats", err))?;

    if update_res.rows_affected() == 0 {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Статистика пользователя не найдена",
        ));
    }

    tx.commit()
        .await
        .map_err(|err| db_error("match_result.commit", err))?;

    Ok(StatusCode::NO_CONTENT)
}
