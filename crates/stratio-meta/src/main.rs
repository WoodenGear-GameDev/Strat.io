//! Мета-сервер Stratio (`stratio-meta`): SQLite, аутентификация, CORS и `GET /health`.
//! Опирается на docs/network_and_meta.md §4–§5:
//! - адрес задаётся `META_SERVER_ADDR` (по умолчанию `127.0.0.1:8080`);
//! - разрешённый источник CORS задаётся `CORS_ORIGIN` (по умолчанию `http://127.0.0.1:5173`);
//! - при старте открывает SQLite (WAL) и гарантирует наличие таблиц `accounts` и `sessions`.

mod auth;
mod db;
mod leaderboard;
mod matchmaking;

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use sqlx::SqlitePool;
use tower_http::cors::{AllowOrigin, CorsLayer};

/// Дефолтный адрес локального мета-сервера (docs/network_and_meta.md §5).
const DEFAULT_ADDR: &str = "127.0.0.1:8080";
/// Дефолтные origin локального Vite-клиента для `AllowOrigin` с `credentials: true`.
const DEFAULT_CORS_ORIGINS: &str = "http://127.0.0.1:5173,http://localhost:5173";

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

    let cors_origin =
        std::env::var("CORS_ORIGIN").unwrap_or_else(|_| DEFAULT_CORS_ORIGINS.to_string());
    let allowed_origins: Vec<HeaderValue> = cors_origin
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(|origin| {
            HeaderValue::from_str(origin)
                .expect("некорректное значение CORS_ORIGIN для HTTP-заголовка")
        })
        .collect();
    // Явный список AllowOrigin + allow_credentials(true): `permissive()` запрещён, т.к. ломает HttpOnly cookie.
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(allowed_origins))
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE])
        .allow_credentials(true);

    // `SqlitePool` внутри обёрнут в `Arc`, поэтому клонирование состояния на каждый запрос дёшево.
    let app = Router::new()
        .route("/health", get(health_handler))
        .with_state(pool.clone())
        .merge(auth::router(pool.clone()))
        .merge(leaderboard::router(pool.clone()))
        .merge(matchmaking::router(pool))
        .layer(cors);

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
