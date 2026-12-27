//! Чистые структуры данных сущностей и событий тика, хранимые внутри `WorldState` и `PlayerBase`.
//! Опирается на docs/architecture.md §5–§9: все доменные данные собраны на одном уровне без
//! зависимости от систем поведения (`movement`, `drone`, `combat`, `pve`, `ai`), что гарантирует DAG.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::arena;
use crate::config::{AttractorConfig, BalanceConfig};
use stratio_types::{BuildingKind, DroneKind, OrderTarget, SlotId, StaticTargetRef, WeaponType};

// ─── Движение базы ────────────────────────────────────────────────────────────

/// Конечный автомат движения и фокуса базы (исключает конфликт во время зарядки телепорта).
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum BaseMotion {
    Idle,
    Order {
        target: OrderTarget,
        last_x: f32,
        last_y: f32,
    },
    Teleporting {
        target_x: f32,
        target_y: f32,
        remaining_sec: f32,
    },
}

impl BaseMotion {
    pub fn is_teleporting(self) -> bool {
        matches!(self, Self::Teleporting { .. })
    }

    pub fn focus(self) -> Option<StaticTargetRef> {
        match self {
            Self::Order {
                target: OrderTarget::Focus(target_ref),
                ..
            } => Some(target_ref),
            _ => None,
        }
    }
}

// ─── Дроны и отряд ────────────────────────────────────────────────────────────

/// Явный конечный автомат поведения дрона (2 роли: гарнизон базы или активный отряд).
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DroneState {
    /// Гарнизон — патрулирует по окружности Вельцля своей базы и защищает её только от вражеских дронов.
    Garrison,
    /// Активный отряд — безоговорочно выполняет текущий `SquadOrder` владельца.
    Squad,
}

impl DroneState {
    pub fn is_squad(self) -> bool {
        matches!(self, Self::Squad)
    }
}

/// Приказ отряда владельца (`OrderTarget` + кэшированные последние координаты цели `last_x, last_y`).
#[derive(Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum SquadOrder {
    #[default]
    None,
    Active {
        target: OrderTarget,
        last_x: f32,
        last_y: f32,
    },
}

impl SquadOrder {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Active { .. })
    }

    pub fn target(self) -> Option<OrderTarget> {
        match self {
            Self::None => None,
            Self::Active { target, .. } => Some(target),
        }
    }

    pub fn snapshot_xy(self) -> Option<(f32, f32)> {
        match self {
            Self::None => None,
            Self::Active {
                target: OrderTarget::Point { x, y },
                ..
            } => Some((x, y)),
            Self::Active { last_x, last_y, .. } => Some((last_x, last_y)),
        }
    }

    /// Проверяет, нацелен ли отряд на сущность `target_id` (и опционально конкретный `slot`).
    pub(crate) fn is_targeting_entity(self, target_id: u32, slot: Option<SlotId>) -> bool {
        matches!(
            self,
            Self::Active {
                target: OrderTarget::Focus(StaticTargetRef::Building(ts)),
                ..
            } if ts.owner_id == target_id && slot.is_none_or(|s| s == ts.slot)
        )
    }

    /// Проверяет, нацелен ли отряд на конкретный Аттрактор `id`.
    pub(crate) fn is_targeting_attractor(self, id: u32) -> bool {
        matches!(
            self,
            Self::Active {
                target: OrderTarget::Focus(StaticTargetRef::Attractor(attractor_id)),
                ..
            } if attractor_id == id
        )
    }

    /// Проверяет, нацелен ли отряд на конкретный кристалл `id`.
    pub(crate) fn is_targeting_crystal(self, id: u32) -> bool {
        matches!(
            self,
            Self::Active {
                target: OrderTarget::Focus(StaticTargetRef::Crystal(crystal_id)),
                ..
            } if crystal_id == id
        )
    }
}

/// Один живой дрон на арене.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Drone {
    pub id: u32,
    pub owner_id: u32,
    /// Слот Казармы на базе владельца, к которой привязан этот дрон (для локального `supply`).
    pub barracks_slot: SlotId,
    pub kind: DroneKind,
    pub state: DroneState,
    pub point_ready: bool,
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub attack_cooldown_sec: f32,
}

/// Данные отряда уровня одного игрока (хранятся прямо в `PlayerBase`).
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct SquadState {
    pub order: SquadOrder,
    pub auto_reinforce: bool,
}

impl Default for SquadState {
    fn default() -> Self {
        Self {
            order: SquadOrder::None,
            auto_reinforce: true,
        }
    }
}

/// Хранилище дронов комнаты (`WorldState.drones`).
#[derive(Serialize, Deserialize)]
pub struct DronesState {
    pub items: Vec<Drone>,
    pub(crate) next_id: u32,
}

impl DronesState {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
        }
    }

    pub(crate) fn remove_player_drones(&mut self, player_id: u32) {
        self.items.retain(|d| d.owner_id != player_id);
    }
}

// ─── Бой, щиты и события тика ─────────────────────────────────────────────────

/// Источник нанесённого урона (6 боевых типов: 3 вида дронов и 3 режима Турели).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DamageSource {
    Raider,
    Shooter,
    Titan,
    TurretAutocannon,
    TurretPlasma,
    TurretSiege,
}

/// Чистый доменный факт тика для внешних сборщиков метрик и логов (`stratio-sim`).
#[derive(Clone, Copy)]
pub enum CoreEvent {
    DamageDealt {
        attacker_id: u32,
        victim_id: Option<u32>,
        source: DamageSource,
        amount: f32,
        target_is_hq: bool,
    },
    TurretStarved { owner_id: u32 },
    HqDestroyed {
        victim_id: u32,
        killer_id: Option<u32>,
        victim_ring: u8,
        killer_ring: Option<u8>,
        victim_hq_level: u8,
    },
    DroneKilled {
        victim_owner_id: u32,
        killer_id: Option<u32>,
        ring: u8,
        is_garrison: bool,
    },
    ModuleDestroyed {
        owner_id: u32,
        kind: BuildingKind,
        via_cascade: bool,
    },
}

/// Одноразовое событие `hitscan`-выстрела (`Autocannon`, `Plasma`, `Siege`, `Shooter`).
#[derive(Clone, Copy)]
pub struct HitscanShotEvent {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: WeaponType,
    pub owner_color: u8,
    pub splash_radius: f32,
}

/// Одноразовое событие контактного удара для резкого клиентского рывка/искр.
#[derive(Clone, Copy)]
pub struct MeleeHitEvent {
    pub drone_id: u32,
    pub dir_u8: u8,
    pub x: f32,
    pub y: f32,
}

/// Событие гибели Ядра игрока для немедленной отправки `ServerMsg::GameOver`.
#[derive(Clone)]
pub struct GameOverEvent {
    pub player_id: u32,
    pub score: u32,
    pub survival_sec: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub killer_name: Option<String>,
}

/// Пятно «красного тумана» (зона активного боя, передаётся поверх тумана войны на миникарту).
#[derive(Clone, Copy)]
pub struct RedFogSpot {
    pub x: f32,
    pub y: f32,
    pub ttl_sec: f32,
}

/// Конечный автомат щита базы (исключает «вечный» иммунитет к давлению колец).
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum BaseShield {
    None,
    /// Спавн-щит (`18` с при входе в комнату).
    Spawn { remaining_sec: f32 },
    /// Щит апа Ядра (`15` с) — также отключает давление колец для гарнизона.
    HqUpgrade { remaining_sec: f32 },
}

impl BaseShield {
    pub fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn is_ring_pressure_immune(self) -> bool {
        matches!(self, Self::HqUpgrade { .. })
    }

    pub(crate) fn tick(&mut self, dt_sec: f32) {
        if let Self::Spawn { remaining_sec } | Self::HqUpgrade { remaining_sec } = self {
            *remaining_sec -= dt_sec;
            if *remaining_sec <= 0.0 {
                *self = Self::None;
            }
        }
    }

    pub fn snapshot_info(self) -> Option<(f32, bool)> {
        match self {
            Self::None => None,
            Self::Spawn { remaining_sec } => Some((remaining_sec, false)),
            Self::HqUpgrade { remaining_sec } => Some((remaining_sec, true)),
        }
    }
}

/// Боевые данные одного игрока (хранятся прямо в `PlayerBase`).
#[derive(Serialize, Deserialize)]
pub struct PlayerCombat {
    pub shield: BaseShield,
    pub last_attacked_sec: f32,
}

impl PlayerCombat {
    pub fn new(spawn_protection_sec: f32) -> Self {
        Self {
            shield: BaseShield::Spawn {
                remaining_sec: spawn_protection_sec,
            },
            last_attacked_sec: 999.0,
        }
    }

    pub fn has_shield(&self) -> bool {
        self.shield.is_active()
    }
}

use stratio_types::RewardKind;

/// Одноразовое событие получения награды для полёта частиц из `(x, y)` в HUD игрока.
#[derive(Clone, Copy)]
pub struct RewardBurstEvent {
    pub player_id: u32,
    pub x: f32,
    pub y: f32,
    pub kind: RewardKind,
    pub amount: f32,
}

/// Боевые буферы уровня всей комнаты (`WorldState.combat`).
#[derive(Default)]
pub struct CombatState {
    pub red_fog: Vec<RedFogSpot>,
    pub last_hitscan_shots: Vec<HitscanShotEvent>,
    pub last_melee_hits: Vec<MeleeHitEvent>,
    pub last_reward_bursts: Vec<RewardBurstEvent>,
    pub last_game_overs: Vec<GameOverEvent>,
}

impl CombatState {
    pub(crate) fn begin_tick(&mut self) {
        self.last_hitscan_shots.clear();
        self.last_melee_hits.clear();
        self.last_reward_bursts.clear();
        self.last_game_overs.clear();
    }

    pub fn take_game_overs(&mut self) -> Vec<GameOverEvent> {
        std::mem::take(&mut self.last_game_overs)
    }
}

// ─── PvE-Аттракторы ───────────────────────────────────────────────────────────

/// Разрушаемая PvE-структура с собственным запасом HP и 20-секундным телеграфом появления.
#[derive(Serialize, Deserialize)]
pub struct Attractor {
    pub id: u32,
    /// Индекс кольца: `1` = Кольцо 2, `2` = Кольцо 3 (в Кольце 1 Аттракторов нет).
    pub ring: u8,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub telegraph_remaining_sec: f32,
    pub damage_by_player: BTreeMap<u32, f32>,
}

impl Attractor {
    pub fn new(id: u32, ring: u8, x: f32, y: f32, balance: &BalanceConfig) -> Self {
        let cfg = &balance.pve.attractor;
        let clamped_ring = ring.clamp(1, 2);
        let max_hp = cfg.hp_by_ring[AttractorConfig::slot_index(clamped_ring)];
        Self {
            id,
            ring: clamped_ring,
            x,
            y,
            radius: cfg.radius,
            hp: max_hp,
            max_hp,
            telegraph_remaining_sec: cfg.telegraph_sec,
            damage_by_player: BTreeMap::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.telegraph_remaining_sec <= 0.0 && self.hp > 0.0
    }

    pub(crate) fn step_telegraph(&mut self, dt_sec: f32) {
        if self.telegraph_remaining_sec > 0.0 {
            self.telegraph_remaining_sec = (self.telegraph_remaining_sec - dt_sec).max(0.0);
        }
    }
}

/// Хранилище и раздельные по кольцам (`[Кольцо 2, Кольцо 3]`) таймеры спавна PvE-Аттракторов (`WorldState.attractors`).
#[derive(Serialize, Deserialize)]
pub struct AttractorState {
    pub items: Vec<Attractor>,
    pub(crate) next_id: u32,
    pub(crate) spawn_timers_sec: [f32; 2],
}

impl AttractorState {
    pub fn new(balance: &BalanceConfig) -> Self {
        let delay = balance.pve.attractor.initial_delay_sec;
        Self {
            items: Vec::new(),
            next_id: 1,
            spawn_timers_sec: [delay; 2],
        }
    }
}

// ─── Энергетические кристаллы ─────────────────────────────────────────────────

/// Разрушаемый золотой кристалл (мелкий или редкий большой), дающий Энергию добившему.
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Crystal {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub is_large: bool,
}

impl Crystal {
    pub fn new(id: u32, x: f32, y: f32, is_large: bool, balance: &BalanceConfig) -> Self {
        let cfg = &balance.pve.crystal;
        let (radius, max_hp) = if is_large {
            (cfg.large_radius, cfg.large_hp)
        } else {
            (cfg.small_radius, cfg.small_hp)
        };
        Self {
            id,
            x,
            y,
            radius,
            hp: max_hp,
            max_hp,
            is_large,
        }
    }
}

/// Хранилище и таймер респавна кристаллов комнаты (`WorldState.crystals`).
#[derive(Serialize, Deserialize)]
pub struct CrystalState {
    pub items: Vec<Crystal>,
    pub(crate) next_id: u32,
    pub(crate) spawn_timer_sec: f32,
}

impl CrystalState {
    /// Создаёт и сразу предзаполняет поле кристаллов равномерно по всей площади арены.
    pub fn new(balance: &BalanceConfig, rng: &mut u64) -> Self {
        let cfg = &balance.pve.crystal;
        let mut state = Self {
            items: Vec::with_capacity(cfg.max_active),
            next_id: 1,
            spawn_timer_sec: cfg.spawn_interval_sec,
        };
        state.prefill(balance, rng);
        state
    }

    fn prefill(&mut self, balance: &BalanceConfig, rng: &mut u64) {
        let cfg = &balance.pve.crystal;
        let max_r = (balance.world.map_radius - cfg.large_radius - 20.0).max(100.0);
        let min_spacing_sq = cfg.min_spacing * cfg.min_spacing;
        let mut pts: Vec<(f32, f32)> = Vec::with_capacity(cfg.max_active);

        for _ in 0..cfg.max_active {
            let Some((x, y)) = arena::best_of_k_in_annulus(
                0.0,
                max_r,
                16,
                &pts,
                min_spacing_sq,
                |_, _| false,
                rng,
            ) else {
                break;
            };
            let is_large = arena::next_unit_f32(rng) < cfg.large_chance;
            let id = self.next_id;
            self.next_id += 1;
            pts.push((x, y));
            self.items.push(Crystal::new(id, x, y, is_large, balance));
        }
    }
}
