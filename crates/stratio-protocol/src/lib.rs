//! Сетевой протокол и общие типы данных Stratio (`stratio-protocol`).
//!
//! Крейт не зависит от других крейтов workspace и используется одинаково
//! на сервере (`stratio-game`), в ядре (`stratio-core`) и в клиентском WASM (`stratio-wasm`).

pub mod config;
pub mod hex;

pub use config::{
    BalanceConfig, CoreLevelConfig, GeneratorLevelConfig, NetConfig, TurretLevelConfig,
};
pub use hex::{HexCoord, Slot, SlotAddr};
use serde::{Deserialize, Serialize};

/// Версия бинарного протокола. При несовпадении сервер закрывает соединение при `Join`.
pub const PROTOCOL_VERSION: u32 = 3;

/// Идентификатор игрока внутри активного матча.
pub type PlayerId = u32;

/// Тип здания на гекс-сетке базы.
///
/// Явное `#[repr(u8)]` позволяет передавать числовой код в рендер-буфер `Float32Array`
/// без строковых сопоставлений.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BuildingKind {
    /// Главное Ядро базы (всегда `Slot::Full` в `(0, 0)`).
    Core = 0,
    /// Генератор Энергии (занимает `Slot::Rhombus(0..=2)`).
    Generator = 1,
    /// Защитная Турель — Автопушка (занимает `Slot::Full`).
    Turret = 2,
}

impl BuildingKind {
    /// Возвращает, требует ли этот тип здания целый гекс (`true`) или ромб (`false`).
    pub const fn is_full_hex(self) -> bool {
        matches!(self, Self::Core | Self::Turret)
    }

    /// Числовой код вида здания для плоских буферов `buildings_buf` / `preview_buf`.
    pub const fn as_f32(self) -> f32 {
        self as u8 as f32
    }
}

/// Сообщения от клиента к серверу (`Client -> Server`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Первичное подключение к комнате.
    Join {
        protocol_version: u32,
        nickname: String,
    },
    /// Построить здание указанного типа в выбранном слоте базы.
    Build {
        seq: u32,
        kind: BuildingKind,
        addr: SlotAddr,
    },
    /// Улучшить существующее здание в указанном слоте до следующего уровня.
    Upgrade {
        seq: u32,
        addr: SlotAddr,
    },
    /// Запустить (или переключить) постепенный ремонт повреждённого здания.
    Repair {
        seq: u32,
        addr: SlotAddr,
    },
    /// Продать (снести) своё здание с возвратом части Энергии.
    Sell {
        seq: u32,
        addr: SlotAddr,
    },
    /// Задать или сбросить ручной фокус турелей базы на вражеское здание.
    /// `target: None` сбрасывает фокус (ПКМ в пустое место арены).
    SetBaseFocus {
        target: Option<(PlayerId, SlotAddr)>,
    },
    /// Периодический пинг для измерения RTT и джиттера сети.
    Ping {
        client_ms: u32,
    },
}

/// Экономическое состояние самого игрока (отправляется в каждом `Snapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SelfState {
    pub energy: f32,
    pub energy_cap: f32,
    pub income_per_sec: f32,
    /// `true`, когда текущая Энергия превышает `energy_cap` (пассивный доход на паузе).
    pub is_overcap: bool,
    /// Текущие боевые очки игрока в матче (за снос вражеских Ядер).
    pub score: u32,
    /// Текущая цель ручного (или автопереключённого на Ядро) фокуса турелей базы.
    pub focus_target: Option<(PlayerId, SlotAddr)>,
}

/// Компактный срез позиции и щита одной базы в `Snapshot` (`20 Гц`).
///
/// Полный состав зданий здесь НЕ передаётся — он приходит отдельным событием
/// `ServerMsg::BaseLayout` только при росте `layout_version`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BaseSnap {
    pub player_id: PlayerId,
    pub x: f32,
    pub y: f32,
    /// Оставшееся время стартового щита неуязвимости (в секундах; `0.0` = щита нет).
    pub shield_sec: f32,
    /// Текущая версия раскладки зданий базы.
    pub layout_version: u32,
}

/// Инкрементальное обновление HP для повреждённого или чинящегося здания.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BuildingHpSnap {
    pub player_id: PlayerId,
    pub addr: SlotAddr,
    pub hp: f32,
    pub repairing: bool,
}

/// Описание одного здания внутри события `ServerMsg::BaseLayout`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BuildingLayoutItem {
    pub addr: SlotAddr,
    pub kind: BuildingKind,
    pub level: u8,
    pub hp: f32,
    pub max_hp: f32,
    pub repairing: bool,
}

/// Снаряд турели в полёте, передаваемый в `Snapshot` для отрисовки на клиенте.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProjectileSnap {
    pub owner_id: PlayerId,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
}

/// Сообщения от сервера к клиенту (`Server -> Client`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    /// Подтверждение входа в матч и выдача `player_id`.
    Welcome {
        player_id: PlayerId,
        tick_rate_hz: u16,
    },
    /// Полная раскладка зданий конкретной базы.
    /// Отправляется только при первом появлении базы или изменении `layout_version`.
    BaseLayout {
        player_id: PlayerId,
        layout_version: u32,
        buildings: Vec<BuildingLayoutItem>,
    },
    /// Регулярный снапшот состояния арены (`20 Гц`).
    Snapshot {
        tick: u32,
        last_ack_seq: u32,
        self_state: SelfState,
        bases: Vec<BaseSnap>,
        /// Только повреждённые или чинящиеся здания (обычно пустой вектор).
        hp_updates: Vec<BuildingHpSnap>,
        /// Летящие снаряды турелей.
        projectiles: Vec<ProjectileSnap>,
    },
    /// Уведомление о гибели Ядра игрока. WebSocket остаётся открытым, чтобы
    /// игрок мог нажать «Играть снова» и отправить новый `ClientMsg::Join`.
    GameOver {
        killer_id: Option<PlayerId>,
        final_score: u32,
    },
    /// Ответ на `ClientMsg::Ping`.
    Pong {
        client_ms: u32,
    },
}

pub fn encode_client_msg(msg: &ClientMsg) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(msg)
}

pub fn decode_client_msg(bytes: &[u8]) -> Result<ClientMsg, postcard::Error> {
    postcard::from_bytes(bytes)
}

pub fn encode_server_msg(msg: &ServerMsg) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(msg)
}

pub fn decode_server_msg(bytes: &[u8]) -> Result<ServerMsg, postcard::Error> {
    postcard::from_bytes(bytes)
}
