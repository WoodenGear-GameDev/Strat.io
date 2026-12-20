//! Обработка одного WebSocket-соединения игрока (`/ws`).
//! Опирается на docs/network_and_meta.md §1–§2:
//! - лимит размера входящего WS-фрейма;
//! - первый обязательный пакет `ClientMsg::Join` с проверкой `PROTOCOL_VERSION` и подписи `join_token`;
//! - приоритетная доставка служебных пакетов (`biased;` + дочитывание `control_rx` при закрытии),
//!   чтобы `ServerMsg::GameOver` никогда не терялся при удалении игрока из комнаты.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use stratio_protocol::{ClientMsg, ErrorCode, PROTOCOL_VERSION, ServerMsg};
use tokio::sync::{mpsc, oneshot};

use crate::loop_20hz::RoomEvent;

/// Максимальный размер одного входящего WS-фрейма/сообщения (4 КБ — с запасом для любых команд).
pub const MAX_WS_FRAME_BYTES: usize = 4096;
/// Максимальное время ожидания первого пакета `Join` после открытия WebSocket.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Личность игрока, подтверждённая при рукопожатии `ClientMsg::Join`.
struct JoinIdentity {
    nickname: String,
    account_id: Option<i64>,
}

/// Жизненный цикл одного подключённого клиента от рукопожатия `Join` до отключения.
pub async fn handle_socket(
    mut socket: WebSocket,
    room_tx: mpsc::Sender<RoomEvent>,
    dev_bypass_auth: bool,
    internal_secret: Option<Arc<str>>,
) {
    let Some(identity) =
        perform_handshake(&mut socket, dev_bypass_auth, internal_secret.as_deref()).await
    else {
        return;
    };

    let (reply_tx, reply_rx) = oneshot::channel();
    if room_tx
        .send(RoomEvent::Join {
            nickname: identity.nickname,
            account_id: identity.account_id,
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

    // Единый цикл сессии с приоритетом `control_rx` (`biased;`):
    // разовые пакеты (`GameOver`, `ActionError`, `Pong`) всегда уходят раньше закрытия `snapshot_rx`.
    loop {
        tokio::select! {
            biased;
            Some(bytes) = receiver.control_rx.recv() => {
                if socket.send(Message::Binary(bytes.into())).await.is_err() {
                    break;
                }
            }
            changed = receiver.snapshot_rx.changed() => {
                if changed.is_err() {
                    // Комната удалила сессию (например, после `GameOver`) — дочитываем все
                    // оставшиеся пакеты из `control_rx`, чтобы `GameOver` гарантированно ушёл в сокет.
                    while let Ok(bytes) = receiver.control_rx.try_recv() {
                        if socket.send(Message::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                    }
                    break;
                }
                let maybe_bytes = receiver.snapshot_rx.borrow_and_update().clone();
                if let Some(bytes) = maybe_bytes
                    && socket.send(Message::Binary(bytes.into())).await.is_err()
                {
                    break;
                }
            }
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
        }
    }

    let _ = room_tx.send(RoomEvent::Disconnect { player_id }).await;
}

/// Ждёт первый бинарный пакет `ClientMsg::Join` в пределах `HANDSHAKE_TIMEOUT`,
/// отвечает на промежуточные WS `Ping`, сверяет `PROTOCOL_VERSION` и проверяет `join_token`.
async fn perform_handshake(
    socket: &mut WebSocket,
    dev_bypass_auth: bool,
    internal_secret: Option<&str>,
) -> Option<JoinIdentity> {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let bytes = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match tokio::time::timeout(remaining, socket.recv()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) => break bytes,
            Ok(Some(Ok(Message::Ping(payload)))) => {
                if socket.send(Message::Pong(payload)).await.is_err() {
                    return None;
                }
            }
            Ok(Some(Ok(Message::Pong(_)))) => continue,
            _ => return None,
        }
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

    if dev_bypass_auth {
        // Даже при включённом `DEV_BYPASS_AUTH` сначала пробуем разобрать валидный JWT из лобби,
        // а если пришёл сырой ник (`?dev=1`), используем его напрямую как гостя.
        if let Some(secret) = internal_secret
            && let Ok(claims) = stratio_protocol::verify_join_token(&join_token, secret)
        {
            return Some(JoinIdentity {
                nickname: claims.nickname,
                account_id: claims.account_id,
            });
        }
        let trimmed = join_token.trim();
        let nickname = if trimmed.is_empty() {
            "Player".to_string()
        } else {
            trimmed.chars().take(24).collect()
        };
        return Some(JoinIdentity {
            nickname,
            account_id: None,
        });
    }

    let Some(secret) = internal_secret else {
        send_error(socket, ErrorCode::Unauthorized).await;
        return None;
    };
    let Ok(claims) = stratio_protocol::verify_join_token(&join_token, secret) else {
        send_error(socket, ErrorCode::Unauthorized).await;
        return None;
    };
    Some(JoinIdentity {
        nickname: claims.nickname,
        account_id: claims.account_id,
    })
}

/// Отправляет разовый `ServerMsg::ActionError` перед закрытием соединения.
async fn send_error(socket: &mut WebSocket, code: ErrorCode) {
    let msg = ServerMsg::ActionError { seq: 0, code };
    if let Ok(bytes) = stratio_protocol::encode_server(&msg) {
        let _ = socket.send(Message::Binary(bytes.into())).await;
    }
}
