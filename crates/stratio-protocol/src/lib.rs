//! Общие сетевые пакеты Stratio (`ClientMsg` / `ServerMsg`) и бинарная сериализация `postcard`.
//! Опирается на docs/network_and_meta.md §1:
//! крейт не зависит от игровой логики (`stratio-core`), веб-сервера и БД — только типы проводов и кодек.

use serde::{Deserialize, Serialize};

/// Текущая версия сетевого протокола (сверяется при `Join` для защиты от устаревшего клиента).
pub const PROTOCOL_VERSION: u16 = 3;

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

impl NetBuildingKind {
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Hq => 0,
            Self::Generator => 1,
            Self::Turret => 2,
            Self::Barracks => 3,
            Self::Node => 4,
            Self::Engine => 5,
        }
    }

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
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Raider => 0,
            Self::Shooter => 1,
            Self::Titan => 2,
        }
    }

    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Raider),
            1 => Some(Self::Shooter),
            2 => Some(Self::Titan),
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
    /// Смена настроек Казармы: пауза и производимый тип дрона.
    SetBarracksMode {
        seq: u32,
        slot: NetSlot,
        paused: bool,
        drone_kind: NetDroneKind,
    },
    /// Мгновенная смена режима Турели (`0` Автопушка, `1` Плазма Lv2+, `2` Осадная Lv3).
    SetTurretMode {
        seq: u32,
        slot: NetSlot,
        mode: u8,
    },
    /// Приказ отряду дронов лететь в точку `(x, y)` (если точка внутри `R_dock` — отзыв домой).
    SquadOrderPoint { x: f32, y: f32 },
    /// Приказ отряду дронов атаковать конкретный вражеский модуль.
    SquadOrderEntity {
        target_player_id: u32,
        slot: NetSlot,
    },
    /// Переключение тумблера «Автоподкрепление».
    SquadSetAutoReinforce { enabled: bool },
    /// Сброс внешней цели и возврат всех дронов в гарнизон (не выключает `auto_reinforce`).
    SquadRecallHome,
    /// Движение базы на Движках в точку `(x, y)`.
    BaseMove { x: f32, y: f32 },
    /// Старт зарядки Гиперпрыжка (`1.05` с) в точку `(x, y)` с номером `seq` для предикта.
    BaseTeleport { seq: u32, x: f32, y: f32 },
    /// Ручной фокус огня турелей и гарнизона на вражеском модуле.
    SetFocus {
        target_player_id: u32,
        slot: NetSlot,
    },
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
        reason: String,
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

/// Одноразовый `hitscan`-выстрел для трассера на клиенте (`0` Авто, `1` Плазма, `2` Осадная, `3` Стрелок).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct HitscanShot {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: u8,
    pub owner_color: u8,
}

/// Одноразовое событие контактного удара дрона (для резкой анимации на 60–120 FPS).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MeleeHit {
    pub drone_id: u32,
    pub dir_u8: u8,
}

/// Глобальный маркер Топ-3 лидеров (передаётся поверх тумана войны).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TopLeaderMarker {
    pub x: f32,
    pub y: f32,
    pub color_id: u8,
    pub rank: u8,
}

/// Засветка дрона высокотирового игрока во внутреннем кольце (`intruder_ping`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct IntruderPing {
    pub x: f32,
    pub y: f32,
    pub color_id: u8,
}

/// Пятно «красного тумана» (зона активного боя на миникарте).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct RedFogMarker {
    pub x: f32,
    pub y: f32,
}

/// Разрушаемый PvE-Аттрактор (или его 20-секундный телеграф) в сетевом снимке.
/// Передаётся всем игрокам поверх тумана войны (для глобального телеграфа и миникарты).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct AttractorSnapshot {
    pub id: u32,
    pub ring: u8,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub telegraph_remaining_sec: f32,
}

/// Снимок мира для одного игрока на конкретном тике сервера (`20` Гц).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub tick: u32,
    pub last_ack_seq: u32,
    pub energy: f32,
    pub essence: f32,
    pub score: u32,
    pub auto_reinforce: bool,
    pub squad_target: Option<(f32, f32)>,
    /// `true`, если по базе игрока нанесли урон в последнюю секунду (для красной виньетки).
    pub under_attack: bool,
    pub bases: Vec<BaseSnapshot>,
    pub drones: Vec<DroneSnapshot>,
    pub attractors: Vec<AttractorSnapshot>,
    pub hitscan_shots: Vec<HitscanShot>,
    pub melee_hits: Vec<MeleeHit>,
    pub top_leaders: Vec<TopLeaderMarker>,
    pub intruder_pings: Vec<IntruderPing>,
    pub red_fog: Vec<RedFogMarker>,
}

/// Активный щит базы в сетевом снимке (спавн-щит `40` с или щит апа Ядра `15` с).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ShieldSnapshot {
    pub remaining_sec: f32,
    pub is_upgrade: bool,
}

/// Активная зарядка Гиперпрыжка базы (`1.05` с) в сетевом снимке.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TeleportSnapshot {
    pub target_x: f32,
    pub target_y: f32,
    pub remaining_sec: f32,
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
    pub zone_radius: f32,
    pub shield: Option<ShieldSnapshot>,
    pub teleport: Option<TeleportSnapshot>,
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
    pub turret_mode: u8,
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
