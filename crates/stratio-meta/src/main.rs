//! Мета-сервер Stratio (`stratio-meta`): SQLite и HTTP-маршрут `GET /health`.
//! Опирается на docs/network_and_meta.md §4–§5:
//! - адрес задаётся `META_SERVER_ADDR` (по умолчанию `127.0.0.1:8080`);
//! - при старте открывает SQLite (WAL) и гарантирует наличие таблиц `accounts` и `sessions`.

mod db;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use sqlx::SqlitePool;

/// Дефолтный адрес локального мета-сервера (docs/network_and_meta.md §5).
const DEFAULT_ADDR: &str = "127.0.0.1:8080";

#[tokio::main]
async fn main() {
    // Инициализируем структурное логирование в stdout (уровень можно менять через RUST_LOG).
    tracing_subscriber::fmt::init();

    let addr = std::env::var("META_SERVER_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_string());
    let pool = db::connect()
        .await
        .expect("не удалось подключиться к SQLite");
    db::init_tables(&pool)
        .await
        .expect("не удалось создать таблицы SQLite");

    // `SqlitePool` внутри обёрнут в `Arc`, поэтому клонирование состояния на каждый запрос дёшево.
    let app = Router::new()
        .route("/health", get(health_handler))
        .with_state(pool);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("не удалось забиндить порт мета-сервера");
    tracing::info!("stratio-meta слушает http://{addr} (GET /health)");

    axum::serve(listener, app)
        .await
        .expect("ошибка сервера stratio-meta");
}

/// Проверяет живость сервиса и SQLite простым запросом `SELECT 1`.
/// Возвращает `200 OK` или `503 Service Unavailable` (без `.unwrap()` в сетевом обработчике).
async fn health_handler(State(pool): State<SqlitePool>) -> impl IntoResponse {
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&pool)
        .await
    {
        Ok(_) => (StatusCode::OK, "ok"),
        Err(err) => {
            tracing::error!(error = %err, "проверка SQLite в /health не прошла");
            (StatusCode::SERVICE_UNAVAILABLE, "db unavailable")
        }
    }
}
