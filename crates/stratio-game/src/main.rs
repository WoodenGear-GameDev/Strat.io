//! Игровая нода Stratio (`stratio-game`): HTTP `GET /health`, WebSocket `/ws` и тик `20` Гц.
//! Опирается на docs/network_and_meta.md §1, §2 и §5:
//! - адрес задаётся `GAME_NODE_ADDR` (по умолчанию `127.0.0.1:8081`);
//! - `DEV_BYPASS_AUTH` выключен по умолчанию (явно включается через `DEV_BYPASS_AUTH=1`);
//! - при выключенном `DEV_BYPASS_AUTH` проверяется подписанный `join_token` через `INTERNAL_SECRET`;
//! - фоново шлёт `POST /internal/heartbeat` и `POST /internal/match-result` в `META_SERVER_URL`.

mod loop_20hz;
mod meta_client;
mod outbound;
mod visibility;
mod ws;

use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use axum::Router;
use axum::extract::{State, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use stratio_core::BalanceConfig;
use tokio::sync::mpsc;

use loop_20hz::RoomEvent;
use meta_client::{DEFAULT_META_SERVER_URL, MetaClient};

/// Дефолтный адрес локальной игровой ноды (docs/network_and_meta.md §5).
const DEFAULT_ADDR: &str = "127.0.0.1:8081";

/// Общее состояние HTTP/WS-роутера Axum (дёшево клонируется на каждый запрос).
#[derive(Clone)]
struct AppState {
    room_tx: mpsc::Sender<RoomEvent>,
    dev_bypass_auth: bool,
    internal_secret: Option<Arc<str>>,
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("GAME_NODE_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.to_string());
    let dev_bypass_auth = std::env::var("DEV_BYPASS_AUTH")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let internal_secret = load_internal_secret(dev_bypass_auth);
    let meta_url = std::env::var("META_SERVER_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_META_SERVER_URL.to_string());
    let meta_client = internal_secret
        .as_ref()
        .map(|secret| MetaClient::new(meta_url.clone(), Arc::clone(secret)));

    let players_online = Arc::new(AtomicU32::new(0));
    if let Some(meta) = &meta_client {
        meta.spawn_heartbeat(Arc::clone(&players_online));
    }

    let balance = BalanceConfig::embedded();
    let room_tx = loop_20hz::spawn_room_loop(balance, players_online, meta_client);
    let state = AppState {
        room_tx,
        dev_bypass_auth,
        internal_secret,
    };

    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/ws", get(ws_handler))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("не удалось забиндить порт игровой ноды");
    println!(
        "stratio-game слушает http://{addr} (GET /health, GET /ws, DEV_BYPASS_AUTH={dev_bypass_auth}, META_SERVER_URL={meta_url})"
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
        .on_upgrade(move |socket| {
            ws::handle_socket(
                socket,
                state.room_tx,
                state.dev_bypass_auth,
                state.internal_secret,
            )
        })
}

/// Загружает `INTERNAL_SECRET` для проверки `join_token` (обязателен в release без `DEV_BYPASS_AUTH`).
fn load_internal_secret(dev_bypass_auth: bool) -> Option<Arc<str>> {
    if let Ok(secret) = std::env::var("INTERNAL_SECRET")
        && !secret.trim().is_empty()
    {
        return Some(Arc::from(secret));
    }
    #[cfg(debug_assertions)]
    {
        let _ = dev_bypass_auth;
        Some(Arc::from(stratio_protocol::DEFAULT_DEV_SECRET))
    }
    #[cfg(not(debug_assertions))]
    {
        if !dev_bypass_auth {
            panic!("INTERNAL_SECRET обязателен в release-сборке при DEV_BYPASS_AUTH=false");
        }
        None
    }
}
