//! Подключение к SQLite и создание таблиц при старте сервера (`stratio-meta`).
//! Опирается на docs/network_and_meta.md §4–§5:
//! - режим `WAL`, `NORMAL` sync, `busy_timeout` и `foreign_keys = ON`;
//! - таблицы создаются обычным `CREATE TABLE IF NOT EXISTS` без отдельной папки миграций.

use std::str::FromStr;
use std::time::Duration;

use serde::Serialize;
use sqlx::SqlitePool;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous,
};

/// Адрес файла SQLite по умолчанию (`mode=rwc` — создать файл, если его ещё нет).
const DEFAULT_DATABASE_URL: &str = "sqlite://stratio.db?mode=rwc";
/// Сколько секунд SQLite ждёт снятия блокировки при одновременной записи.
const BUSY_TIMEOUT_SECS: u64 = 5;
/// Максимальное число соединений в пуле SQLite для одной ноды мета-сервера.
const MAX_CONNECTIONS: u32 = 5;

/// Данные аккаунта, нужные только для проверки пароля при входе.
/// Хранятся отдельно от `AccountProfile`, чтобы `password_hash` случайно не попал в JSON-ответ.
#[derive(sqlx::FromRow)]
pub struct AccountAuth {
    pub id: i64,
    pub password_hash: String,
}

/// Публичный профиль и агрегаты статистики аккаунта для `GET /api/auth/me`.
#[derive(Serialize, sqlx::FromRow)]
pub struct AccountProfile {
    pub id: i64,
    pub username: String,
    pub games_played: i64,
    pub best_score: i64,
    pub total_kills: i64,
    pub best_survival_sec: i64,
}

/// Ошибка создания аккаунта: разделяет конфликт уникальности имени и сбой БД.
pub enum CreateAccountError {
    UsernameTaken,
    Db(sqlx::Error),
}

/// Открывает пул соединений SQLite с нужными PRAGMA-настройками.
/// Читает `DATABASE_URL` из окружения (или берёт `DEFAULT_DATABASE_URL`).
/// Возвращает `Result`: при ошибке подключения пробрасывает `sqlx::Error` наверх через `?`.
pub async fn connect() -> Result<SqlitePool, sqlx::Error> {
    let database_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());

    // Разбираем строку подключения и явно задаём настройки надёжности и конкурентности SQLite.
    let options = SqliteConnectOptions::from_str(&database_url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(BUSY_TIMEOUT_SECS))
        .foreign_keys(true);

    SqlitePoolOptions::new()
        .max_connections(MAX_CONNECTIONS)
        .connect_with(options)
        .await
}

/// Создаёт таблицы `accounts`, `sessions` и индекс по сроку жизни сессии, если их ещё нет.
/// Принимает общую ссылку `&SqlitePool` (пул внутри уже потокобезопасен) и не требует `mut`.
pub async fn init_tables(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    // Таблица аккаунтов: COLLATE NOCASE делает логин уникальным без учёта регистра.
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS accounts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            username TEXT UNIQUE NOT NULL COLLATE NOCASE,
            password_hash TEXT NOT NULL,
            created_at INTEGER NOT NULL DEFAULT (unixepoch()),
            games_played INTEGER NOT NULL DEFAULT 0,
            best_score INTEGER NOT NULL DEFAULT 0,
            total_kills INTEGER NOT NULL DEFAULT 0,
            best_survival_sec INTEGER NOT NULL DEFAULT 0
        )",
    )
    .execute(pool)
    .await?;

    // Таблица сессий: при удалении аккаунта его сессии удаляются каскадно (ON DELETE CASCADE).
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY,
            account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
            expires_at INTEGER NOT NULL
        )",
    )
    .execute(pool)
    .await?;

    // Индекс ускоряет выборку и очистку просроченных сессий по `expires_at`.
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_sessions_expires_at ON sessions(expires_at)")
        .execute(pool)
        .await?;

    Ok(())
}

/// Создаёт новый аккаунт с уже захэшированным паролем и возвращает его `id`.
/// При совпадении `username` (без учёта регистра из-за `COLLATE NOCASE`) возвращает `UsernameTaken`.
pub async fn create_account(
    pool: &SqlitePool,
    username: &str,
    password_hash: &str,
) -> Result<i64, CreateAccountError> {
    let result = sqlx::query_scalar::<_, i64>(
        "INSERT INTO accounts (username, password_hash) VALUES (?, ?) RETURNING id",
    )
    .bind(username)
    .bind(password_hash)
    .fetch_one(pool)
    .await;

    match result {
        Ok(account_id) => Ok(account_id),
        Err(sqlx::Error::Database(db_err)) if db_err.is_unique_violation() => {
            Err(CreateAccountError::UsernameTaken)
        }
        Err(err) => Err(CreateAccountError::Db(err)),
    }
}

/// Ищет аккаунт по `username` для проверки пароля при входе (`POST /api/auth/login`).
/// Возвращает `None`, если пользователь с таким именем не найден.
pub async fn find_account_by_username(
    pool: &SqlitePool,
    username: &str,
) -> Result<Option<AccountAuth>, sqlx::Error> {
    sqlx::query_as::<_, AccountAuth>("SELECT id, password_hash FROM accounts WHERE username = ?")
        .bind(username)
        .fetch_optional(pool)
        .await
}

/// Сохраняет новую сессию в таблицу `sessions` со сроком жизни `expires_at` (Unix-секунды).
pub async fn create_session(
    pool: &SqlitePool,
    id: &str,
    account_id: i64,
    expires_at: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO sessions (id, account_id, expires_at) VALUES (?, ?, ?)")
        .bind(id)
        .bind(account_id)
        .bind(expires_at)
        .execute(pool)
        .await?;

    Ok(())
}

/// Возвращает профиль аккаунта по `session_id`, только если сессия ещё не истекла.
/// Проверка `expires_at > unixepoch()` отсекает просроченные cookie прямо на уровне SQL.
pub async fn find_account_by_session(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Option<AccountProfile>, sqlx::Error> {
    sqlx::query_as::<_, AccountProfile>(
        "SELECT a.id, a.username, a.games_played, a.best_score, a.total_kills, a.best_survival_sec
         FROM sessions s
         JOIN accounts a ON a.id = s.account_id
         WHERE s.id = ? AND s.expires_at > unixepoch()",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
}

/// Удаляет сессию по `id` при выходе пользователя (`POST /api/auth/logout`).
pub async fn delete_session(pool: &SqlitePool, session_id: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM sessions WHERE id = ?")
        .bind(session_id)
        .execute(pool)
        .await?;

    Ok(())
}
