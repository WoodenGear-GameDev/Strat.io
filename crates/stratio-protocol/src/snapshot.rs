//! Сетевые снимки мира `WorldSnapshot` и вложенных сущностей (`docs/network_and_meta.md` §1, §3).
//! Передаются от `stratio-game` к `stratio-wasm` на `20` Гц после фильтрации туманом войны.

use serde::{Deserialize, Serialize};

use crate::messages::{
    NetBuildingKind, NetDroneKind, NetDroneRole, NetRewardKind, NetSlot, NetTurretMode,
    NetWeaponType,
};

/// Одноразовый `hitscan`-выстрел для трассера на клиенте.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct HitscanShot {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: NetWeaponType,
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

/// Одноразовое событие полёта частиц ресурса из `(x, y)` в HUD игрока.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct RewardBurst {
    pub x: f32,
    pub y: f32,
    pub kind: NetRewardKind,
    pub amount: f32,
}

/// Разрушаемый золотой энергетический кристалл (передаётся через туман войны).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct CrystalSnapshot {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub is_large: bool,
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
    pub crystals: Vec<CrystalSnapshot>,
    pub hitscan_shots: Vec<HitscanShot>,
    pub melee_hits: Vec<MeleeHit>,
    pub reward_bursts: Vec<RewardBurst>,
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
/// Для чужих баз `target` всегда `None` (Anti-MapHack: враг видит зарядку, но не точку прилёта).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TeleportSnapshot {
    pub target: Option<(f32, f32)>,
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
/// Для чужих баз `energy_invested` и `essence_invested` обнуляются (Anti-MapHack).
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
    pub turret_mode: NetTurretMode,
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
