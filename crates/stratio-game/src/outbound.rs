//! Исходящий транспорт одного игрока со сбросом устаревших снапшотов (Drop-oldest).
//! Опирается на docs/network_and_meta.md §1 (`outbound.rs`):
//! - разовые ответы (`Welcome`, `Pong`, `ActionError`) идут через надёжный канал `mpsc`;
//! - периодические `Snapshot` (`20` Гц) идут через 1-слотовый канал `watch`, где новый кадр
//!   автоматически перезаписывает неотправленный старый (память не растёт, задержка не копится).

use tokio::sync::{mpsc, watch};

/// Размер буфера для надёжных разовых пакетов одного игрока (`Welcome`, `Pong`, `ActionError`).
const CONTROL_CHANNEL_CAP: usize = 32;

/// Серверная сторона исходящих каналов игрока (хранится в комнате `loop_20hz.rs`).
pub struct ClientSender {
    /// Канал разовых служебных пакетов, которые нельзя терять.
    control_tx: mpsc::Sender<Vec<u8>>,
    /// 1-слотовый канал Drop-oldest для последнего `Snapshot`.
    snapshot_tx: watch::Sender<Option<Vec<u8>>>,
}

/// Клиентская сторона исходящих каналов (читается в WS-сессии `ws.rs`).
pub struct ClientReceiver {
    pub control_rx: mpsc::Receiver<Vec<u8>>,
    pub snapshot_rx: watch::Receiver<Option<Vec<u8>>>,
}

/// Создаёт пару `(ClientSender, ClientReceiver)` для одного подключившегося игрока.
pub fn channel() -> (ClientSender, ClientReceiver) {
    let (control_tx, control_rx) = mpsc::channel(CONTROL_CHANNEL_CAP);
    let (snapshot_tx, snapshot_rx) = watch::channel(None);
    (
        ClientSender {
            control_tx,
            snapshot_tx,
        },
        ClientReceiver {
            control_rx,
            snapshot_rx,
        },
    )
}

impl ClientSender {
    /// Отправляет разовый служебный пакет (`Welcome`, `Pong`, `ActionError`).
    /// Не блокирует цикл `20` Гц, если клиент перестал читать сокет.
    pub fn send_control(&self, bytes: Vec<u8>) {
        let _ = self.control_tx.try_send(bytes);
    }

    /// Перезаписывает последний `Snapshot` в 1-слотовом канале (Drop-oldest).
    pub fn send_snapshot(&self, bytes: Vec<u8>) {
        let _ = self.snapshot_tx.send_replace(Some(bytes));
    }
}
