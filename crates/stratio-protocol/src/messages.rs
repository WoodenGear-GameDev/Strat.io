//! Сетевые сообщения `ClientMsg` / `ServerMsg`, перечисления протокола и бинарный кодек `postcard`.
//! Опирается на docs/network_and_meta.md §1: все перечисления типизированы без ручных `to_u8`/`from_u8`.

use serde::{Deserialize, Serialize};

use crate::snapshot::WorldSnapshot;

/// Текущая версия сетевого протокола (сверяется при `Join` для защиты от устаревшего клиента).
pub const PROTOCOL_VERSION: u16 = 9;

/// Дискретный адрес статичной цели на проводе для единого `NetOrderTarget`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetStaticTargetRef {
    Building { target_player_id: u32, slot: NetSlot },
    Attractor(u32),
    Crystal(u32),
}

/// Единая цель приказа базы или отряда дронов на проводе.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum NetOrderTarget {
    Point { x: f32, y: f32 },
    Focus(NetStaticTargetRef),
}

/// Дискретный адрес слота базы на проводе: целый гекс или один из 3 ромбов (`sector = 0..=2`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetSlot {
    Full { q: i32, r: i32 },
    Rhombus { q: i32, r: i32, sector: u8 },
}

/// Вид модуля базы на проводе (соответствует 6 видам из docs/architecture.md §6).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetBuildingKind {
    Hq = 0,
    Generator = 1,
    Turret = 2,
    Barracks = 3,
    Node = 4,
    Engine = 5,
}

/// Тип дрона на проводе (Рейдер / Стрелок / Титан).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetDroneKind {
    Raider = 0,
    Shooter = 1,
    Titan = 2,
}

/// Роль дрона на проводе (гарнизон базы или активный отряд).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetDroneRole {
    Garrison,
    Squad,
}

/// Режим стрельбы Турели на проводе (Автопушка / Плазма Lv2+ / Осадная Lv3).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetTurretMode {
    Autocannon = 0,
    Plasma = 1,
    Siege = 2,
}

/// Тип ресурса для одноразового эффекта частиц, летящих в HUD (`RewardBurst`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetRewardKind {
    Energy = 0,
    Essence = 1,
}

/// Тип оружия для трассера `hitscan`-выстрела на клиенте.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum NetWeaponType {
    Autocannon = 0,
    Plasma = 1,
    Siege = 2,
    Shooter = 3,
}

impl NetBuildingKind {
    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Hq),
            1 => Some(Self::Generator),
            2 => Some(Self::Turret),
            3 => Some(Self::Barracks),
            4 => Some(Self::Node),
            5 => Some(Self::Engine),
            _ => None,
        }
    }
}

impl NetDroneKind {
    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Raider),
            1 => Some(Self::Shooter),
            2 => Some(Self::Titan),
            _ => None,
        }
    }
}

impl NetTurretMode {
    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Autocannon),
            1 => Some(Self::Plasma),
            2 => Some(Self::Siege),
            _ => None,
        }
    }
}

impl NetWeaponType {
    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Autocannon),
            1 => Some(Self::Plasma),
            2 => Some(Self::Siege),
            3 => Some(Self::Shooter),
            _ => None,
        }
    }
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
    /// Смена производимого типа дрона в Казарме.
    SetBarracksMode {
        seq: u32,
        slot: NetSlot,
        drone_kind: NetDroneKind,
    },
    /// Мгновенная смена режима Турели.
    SetTurretMode {
        seq: u32,
        slot: NetSlot,
        mode: NetTurretMode,
    },
    /// Единый приказ отряду дронов (`Point` внутри `R_dock` отзывает домой).
    SquadOrder { seq: u32, target: NetOrderTarget },
    /// Переключение тумблера «Автоподкрепление».
    SquadSetAutoReinforce { seq: u32, enabled: bool },
    /// Сброс внешней цели и возврат всех дронов в гарнизон (не выключает `auto_reinforce`).
    SquadRecallHome { seq: u32 },
    /// Единый приказ базе (`Point` — движение на Движках, `Focus` — фокус турелей и подтягивание, `None` — стоп).
    BaseOrder { target: Option<NetOrderTarget> },
    /// Старт зарядки Гиперпрыжка (`1.05` с) в точку `(x, y)` с номером `seq` для предикта.
    BaseTeleport { seq: u32, x: f32, y: f32 },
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
    /// Ответ на `Ping` с эхом клиентской метки времени, номером тика и фактическим TPS сервера.
    Pong {
        client_ts_ms: u32,
        server_tick: u32,
        server_tps: f32,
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
