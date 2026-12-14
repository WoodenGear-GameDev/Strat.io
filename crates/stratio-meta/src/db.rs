//! Подключение к SQLite и создание таблиц при старте сервера (`stratio-meta`).
//! Опирается на docs/network_and_meta.md §4–§5:
//! - режим `WAL`, `NORMAL` sync, `busy_timeout` и `foreign_keys = ON`;
//! - таблицы создаются обычным `CREATE TABLE IF NOT EXISTS` без отдельной папки миграций.

use std::str::FromStr;
use std::time::Duration;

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
