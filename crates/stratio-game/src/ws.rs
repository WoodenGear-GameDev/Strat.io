//! Обработка одного WebSocket-соединения игрока (`/ws`).
//! Опирается на docs/network_and_meta.md §1:
//! - лимит размера входящего WS-фрейма;
//! - первый обязательный пакет `ClientMsg::Join` с проверкой `PROTOCOL_VERSION` и `DEV_BYPASS_AUTH`;
//! - при закрытии WS отправляется `RoomEvent::Disconnect`.

use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use stratio_protocol::{ClientMsg, ErrorCode, PROTOCOL_VERSION, ServerMsg};
use tokio::sync::{mpsc, oneshot};

use crate::loop_20hz::RoomEvent;

/// Максимальный размер одного входящего WS-фрейма/сообщения (4 КБ — с запасом для любых команд).
pub const MAX_WS_FRAME_BYTES: usize = 4096;
/// Максимальное время ожидания первого пакета `Join` после открытия WebSocket.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Жизненный цикл одного подключённого клиента от рукопожатия `Join` до отключения.
pub async fn handle_socket(
    mut socket: WebSocket,
    room_tx: mpsc::Sender<RoomEvent>,
    dev_bypass_auth: bool,
) {
    let Some(nickname) = perform_handshake(&mut socket, dev_bypass_auth).await else {
        return;
    };

    let (reply_tx, reply_rx) = oneshot::channel();
    if room_tx
        .send(RoomEvent::Join {
            nickname,
            reply: reply_tx,
        })
        .await
        .is_err()
    {
        return;
    }

    let (player_id, mut receiver) = match reply_rx.await {
        Ok(Ok(joined)) => joined,
        Ok(Err(code)) => {
            send_error(&mut socket, code).await;
            return;
        }
        Err(_) => return,
    };

    // Отправляем `Welcome` строго ДО входа в `tokio::select!`, чтобы первый `Snapshot`
    // физически не мог обогнать `Welcome` и прийти к клиенту с `my_player_id == None`.
    let welcome = ServerMsg::Welcome {
        player_id,
        protocol_version: PROTOCOL_VERSION,
    };
    let welcome_sent = match stratio_protocol::encode_server(&welcome) {
        Ok(bytes) => socket.send(Message::Binary(bytes.into())).await.is_ok(),
        Err(_) => false,
    };
    if !welcome_sent {
        let _ = room_tx.send(RoomEvent::Disconnect { player_id }).await;
        return;
    }

    // Единый цикл сессии: одновременно читаем команды клиента и отправляем ответы + снапшоты.
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Binary(bytes))) => {
                        if let Ok(msg) = stratio_protocol::decode_client(&bytes) {
                            let _ = room_tx.send(RoomEvent::ClientPacket { player_id, msg }).await;
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
            Some(bytes) = receiver.control_rx.recv() => {
                if socket.send(Message::Binary(bytes.into())).await.is_err() {
                    break;
                }
            }
            changed = receiver.snapshot_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let maybe_bytes = receiver.snapshot_rx.borrow_and_update().clone();
                if let Some(bytes) = maybe_bytes
                    && socket.send(Message::Binary(bytes.into())).await.is_err()
                {
                    break;
                }
            }
        }
    }

    let _ = room_tx.send(RoomEvent::Disconnect { player_id }).await;
}

/// Ждёт первый бинарный пакет `ClientMsg::Join` с таймаутом `HANDSHAKE_TIMEOUT`,
/// сверяет `PROTOCOL_VERSION` и извлекает ник.
async fn perform_handshake(socket: &mut WebSocket, dev_bypass_auth: bool) -> Option<String> {
    let Ok(Some(Ok(Message::Binary(bytes)))) =
        tokio::time::timeout(HANDSHAKE_TIMEOUT, socket.recv()).await
    else {
        return None;
    };
    let Ok(ClientMsg::Join {
        protocol_version,
        join_token,
    }) = stratio_protocol::decode_client(&bytes)
    else {
        return None;
    };

    if protocol_version != PROTOCOL_VERSION {
        send_error(socket, ErrorCode::ProtocolMismatch).await;
        return None;
    }

    if !dev_bypass_auth {
        send_error(socket, ErrorCode::Unauthorized).await;
        return None;
    }

    let trimmed = join_token.trim();
    let nickname = if trimmed.is_empty() {
        "Player".to_string()
    } else {
        trimmed.chars().take(24).collect()
    };
    Some(nickname)
}

/// Отправляет разовый `ServerMsg::ActionError` перед закрытием соединения.
async fn send_error(socket: &mut WebSocket, code: ErrorCode) {
    let msg = ServerMsg::ActionError { seq: 0, code };
    if let Ok(bytes) = stratio_protocol::encode_server(&msg) {
        let _ = socket.send(Message::Binary(bytes.into())).await;
    }
}
