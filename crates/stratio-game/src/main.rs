//! Игровая нода Stratio (`stratio-game`): HTTP `GET /health`, WebSocket `/ws` и тик `20` Гц.
//! Опирается на docs/network_and_meta.md §1 и §5:
//! - адрес задаётся `GAME_NODE_ADDR` (по умолчанию `127.0.0.1:8081`);
//! - `DEV_BYPASS_AUTH` временно включён по умолчанию (до реализации `stratio-meta` в Треке B);
//!   явно выключается через `DEV_BYPASS_AUTH=0` или `false`.

mod loop_20hz;
mod outbound;
mod visibility;
mod ws;

use axum::Router;
use axum::extract::{State, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use stratio_core::BalanceConfig;
use tokio::sync::mpsc;

use loop_20hz::RoomEvent;

/// Дефолтный адрес локальной игровой ноды (docs/network_and_meta.md §5).
const DEFAULT_ADDR: &str = "127.0.0.1:8081";

/// Общее состояние HTTP/WS-роутера Axum (дёшево клонируется на каждый запрос).
#[derive(Clone)]
struct AppState {
    room_tx: mpsc::Sender<RoomEvent>,
    dev_bypass_auth: bool,
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("GAME_NODE_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_string());
    // Пока `stratio-meta` ещё не создан, dev-обход авторизации включён по умолчанию,
    // чтобы деплой на VPS работал сразу без правки `/etc/stratio/stratio.env`.
    // При появлении `stratio-meta` (Трек B) дефолт вернётся в `false`.
    let dev_bypass_auth = std::env::var("DEV_BYPASS_AUTH")
        .map(|v| !(v == "0" || v.eq_ignore_ascii_case("false")))
        .unwrap_or(true);

    let balance = BalanceConfig::embedded();
    let room_tx = loop_20hz::spawn_room_loop(balance);
    let state = AppState {
        room_tx,
        dev_bypass_auth,
    };

    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/ws", get(ws_handler))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("не удалось забиндить порт игровой ноды");
    println!(
        "stratio-game слушает http://{addr} (GET /health, GET /ws, DEV_BYPASS_AUTH={dev_bypass_auth})"
    );
    axum::serve(listener, app)
        .await
        .expect("ошибка сервера stratio-game");
}

/// Простой healthcheck (`200 OK`) для мониторинга и обратного прокси.
async fn health_handler() -> &'static str {
    "ok"
}

/// Обновляет HTTP-запрос до WebSocket с жёстким лимитом размера фрейма.
async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.max_frame_size(ws::MAX_WS_FRAME_BYTES)
        .max_message_size(ws::MAX_WS_FRAME_BYTES)
        .on_upgrade(move |socket| ws::handle_socket(socket, state.room_tx, state.dev_bypass_auth))
}
