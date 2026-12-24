//! Сетевые сообщения `ClientMsg` / `ServerMsg`, перечисления протокола и бинарный кодек `postcard`.
//! Опирается на docs/network_and_meta.md §1: все перечисления типизированы без ручных `to_u8`/`from_u8`.

use serde::{Deserialize, Serialize};
use stratio_types::{BuildingKind, DroneKind, OrderTarget, SlotId, TurretMode};

use crate::snapshot::WorldSnapshot;

/// Текущая версия сетевого протокола (сверяется при `Join` для защиты от устаревшего клиента).
pub const PROTOCOL_VERSION: u16 = 13;

/// Компактная сводка времени тика и нагрузки сервера за последнюю секунду (для `?dbg=1`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct ServerMetrics {
    pub tick_avg_ms: f32,
    pub tick_max_ms: f32,
    pub p1_ms: f32,
    pub step_ms: f32,
    pub snap_ms: f32,
    pub bases: u16,
    pub drones: u16,
    pub clients: u16,
}

/// Короткий код отказа сервера в ответ на вход или действие игрока.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ErrorCode {
    /// Версия клиента не совпадает с сервером — нужно обновить страницу.
    ProtocolMismatch,
    /// Сервер требует авторизацию (`DEV_BYPASS_AUTH` выключен или токен невалиден).
    Unauthorized,
    /// Комната достигла лимита `max_players`.
    RoomFull,
    /// Слот занят, вне зоны или нарушает правило общего ребра.
    InvalidSlot,
    /// Не хватает Энергии или Эссенции (либо модуль уже максимального уровня).
    NotEnoughResources,
}

/// Пакеты, отправляемые клиентом на игровую ноду `stratio-game` по бинарному WebSocket.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Первый обязательный пакет после открытия WS (`join_token` в dev-режиме несёт ник).
    Join {
        protocol_version: u16,
        join_token: String,
    },
    /// Постройка нового модуля Lv1 в указанный слот.
    Build {
        seq: u32,
        slot: SlotId,
        kind: BuildingKind,
    },
    /// Улучшение существующего модуля на `+1` уровень.
    Upgrade { seq: u32, slot: SlotId },
    /// Запуск плавного ремонта повреждённого модуля.
    Repair { seq: u32, slot: SlotId },
    /// Добровольная продажа модуля (с каскадом без возврата и без руин).
    Sell { seq: u32, slot: SlotId },
    /// Смена производимого типа дрона в Казарме.
    SetBarracksMode {
        seq: u32,
        slot: SlotId,
        drone_kind: DroneKind,
    },
    /// Мгновенная смена режима Турели.
    SetTurretMode {
        seq: u32,
        slot: SlotId,
        mode: TurretMode,
    },
    /// Единый приказ отряду дронов (`Point` внутри `R_dock` отзывает домой).
    SquadOrder { seq: u32, target: OrderTarget },
    /// Переключение тумблера «Автоподкрепление».
    SquadSetAutoReinforce { seq: u32, enabled: bool },
    /// Сброс внешней цели и возврат всех дронов в гарнизон (не выключает `auto_reinforce`).
    SquadRecallHome { seq: u32 },
    /// Единый приказ базе (`Point` — движение на Движках, `Focus` — фокус турелей и подтягивание, `None` — стоп).
    BaseOrder {
        seq: u32,
        target: Option<OrderTarget>,
    },
    /// Старт зарядки Гиперпрыжка (`1.05` с) в точку `(x, y)` с номером `seq` для предикта.
    BaseTeleport { seq: u32, x: f32, y: f32 },
    /// Включение/выключение режима прицеливания Гиперпрыжка (пауза турелей и казарм на сервере).
    SetTeleportAim { seq: u32, active: bool },
    /// Замер задержки (RTT) до сервера.
    Ping { client_ts_ms: u32 },
}

/// Пакеты, отправляемые игровой нодой `stratio-game` клиенту.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Подтверждение успешного входа в комнату и выданный `player_id`.
    Welcome {
        player_id: u32,
        protocol_version: u16,
    },
    /// Полный отфильтрованный по туману войны снимок мира на `20` Гц.
    Snapshot(WorldSnapshot),
    /// Таблица лидеров текущего матча (`~1` Гц).
    MatchLeaderboard { entries: Vec<LeaderboardEntry> },
    /// Разовый пакет при гибели Ядра игрока.
    GameOver {
        score: u32,
        survival_sec: u32,
        kills: u32,
        buildings_destroyed: u32,
        killer_name: Option<String>,
    },
    /// Ответ на `Ping` с эхом клиентской метки времени, номером тика, TPS и метриками сервера.
    Pong {
        client_ts_ms: u32,
        server_tick: u32,
        server_tps: f32,
        metrics: ServerMetrics,
    },
    /// Отказ на конкретное действие `seq` или вход (`seq = 0`).
    ActionError { seq: u32, code: ErrorCode },
}

/// Строка таблицы лидеров текущего матча (`MatchLeaderboard`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeaderboardEntry {
    pub nickname: String,
    pub color_id: u8,
    pub score: u32,
    pub kills: u32,
}

/// Кодирует пакет клиента в компактный бинарный буфер `postcard`.
pub fn encode_client(msg: &ClientMsg) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(msg)
}

/// Декодирует входящий бинарный буфер `postcard` в пакет клиента.
pub fn decode_client(bytes: &[u8]) -> Result<ClientMsg, postcard::Error> {
    postcard::from_bytes(bytes)
}

/// Кодирует пакет сервера в компактный бинарный буфер `postcard`.
pub fn encode_server(msg: &ServerMsg) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(msg)
}

/// Декодирует входящий бинарный буфер `postcard` в пакет сервера.
pub fn decode_server(bytes: &[u8]) -> Result<ServerMsg, postcard::Error> {
    postcard::from_bytes(bytes)
}
