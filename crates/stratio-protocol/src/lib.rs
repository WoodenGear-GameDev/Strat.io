//! Общие сетевые пакеты Stratio (`ClientMsg` / `ServerMsg`) и бинарная сериализация `postcard`.
//! Опирается на docs/network_and_meta.md §1:
//! крейт не зависит от игровой логики (`stratio-core`), веб-сервера и БД — только типы проводов и кодек.

use serde::{Deserialize, Serialize};

/// Текущая версия сетевого протокола (сверяется при `Join` для защиты от устаревшего клиента).
pub const PROTOCOL_VERSION: u16 = 1;

/// Дискретный адрес слота базы на проводе: целый гекс или один из 3 ромбов (`sector = 0..=2`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetSlot {
    Full { q: i32, r: i32 },
    Rhombus { q: i32, r: i32, sector: u8 },
}

/// Вид модуля базы на проводе (соответствует 6 видам из docs/architecture.md §6).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetBuildingKind {
    Hq,
    Generator,
    Turret,
    Barracks,
    Node,
    Engine,
}

/// Тип дрона на проводе (Рейдер / Стрелок / Титан).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetDroneKind {
    Raider,
    Shooter,
    Titan,
}

/// Роль дрона на проводе (гарнизон базы или активный отряд).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetDroneRole {
    Garrison,
    Squad,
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
        slot: NetSlot,
        kind: NetBuildingKind,
    },
    /// Улучшение существующего модуля на `+1` уровень.
    Upgrade { seq: u32, slot: NetSlot },
    /// Запуск плавного ремонта повреждённого модуля.
    Repair { seq: u32, slot: NetSlot },
    /// Добровольная продажа модуля (с каскадом без возврата и без руин).
    Sell { seq: u32, slot: NetSlot },
    /// Смена настроек Казармы: пауза и производимый тип дрона.
    SetBarracksMode {
        seq: u32,
        slot: NetSlot,
        paused: bool,
        drone_kind: NetDroneKind,
    },
    /// Приказ отряду дронов лететь в точку `(x, y)` (если точка внутри `R_dock` — отзыв домой).
    SquadOrderPoint { x: f32, y: f32 },
    /// Переключение тумблера «Автоподкрепление».
    SquadSetAutoReinforce { enabled: bool },
    /// Сброс внешней цели и возврат всех дронов в гарнизон (не выключает `auto_reinforce`).
    SquadRecallHome,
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
    /// Полный снимок состояния мира на `20` Гц.
    Snapshot(WorldSnapshot),
    /// Ответ на `Ping` с эхом клиентской метки времени и номером серверного тика.
    Pong { client_ts_ms: u32, server_tick: u32 },
    /// Отказ на конкретное действие `seq` или вход (`seq = 0`).
    ActionError { seq: u32, code: ErrorCode },
}

/// Снимок мира для одного игрока на конкретном тике сервера (`20` Гц).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub tick: u32,
    pub last_ack_seq: u32,
    pub energy: f32,
    pub essence: f32,
    pub auto_reinforce: bool,
    pub squad_target: Option<(f32, f32)>,
    pub bases: Vec<BaseSnapshot>,
    pub drones: Vec<DroneSnapshot>,
}

/// Состояние одной базы на арене внутри `WorldSnapshot`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BaseSnapshot {
    pub player_id: u32,
    pub nickname: String,
    pub color_id: u8,
    pub x: f32,
    pub y: f32,
    pub welzl_x: f32,
    pub welzl_y: f32,
    pub welzl_radius: f32,
    pub buildings: Vec<BuildingSnapshot>,
    pub ruins: Vec<RuinSnapshot>,
}

/// Состояние активного плавного ремонта одного модуля в сетевом снимке.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct RepairSnapshot {
    pub remaining_hp: f32,
    pub hp_per_sec: f32,
}

/// Один живой модуль базы в сетевом снимке.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct BuildingSnapshot {
    pub slot: NetSlot,
    pub kind: NetBuildingKind,
    pub level: u8,
    pub hp: f32,
    pub max_hp: f32,
    pub energy_invested: f32,
    pub essence_invested: f32,
    pub repair: Option<RepairSnapshot>,
    pub barracks_paused: bool,
    pub barracks_drone: NetDroneKind,
}

/// Один живой дрон на арене внутри `WorldSnapshot`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct DroneSnapshot {
    pub id: u32,
    pub owner_id: u32,
    pub color_id: u8,
    pub kind: NetDroneKind,
    pub role: NetDroneRole,
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub max_hp: f32,
}

/// Одна активная руина в сетевом снимке.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct RuinSnapshot {
    pub slot: NetSlot,
    pub remaining_sec: f32,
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
