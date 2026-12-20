//! Чистые структуры данных сущностей и событий тика, хранимые внутри `WorldState` и `PlayerBase`.
//! Опирается на docs/architecture.md §5–§9: все доменные данные собраны на одном уровне без
//! зависимости от систем поведения (`movement`, `drone`, `combat`, `pve`, `ai`), что гарантирует DAG.

use std::collections::BTreeMap;

use crate::config::BalanceConfig;
use crate::types::{BuildingKind, DroneKind, SlotId, TargetSlot};

// ─── Движение базы ────────────────────────────────────────────────────────────

/// Конечный автомат движения базы (исключает конфликт `BaseMove` во время зарядки телепорта).
#[derive(Clone, Copy, PartialEq)]
pub enum BaseMotion {
    Idle,
    MoveTo {
        x: f32,
        y: f32,
    },
    Teleporting {
        target_x: f32,
        target_y: f32,
        remaining_sec: f32,
    },
}

// ─── Дроны и отряд ────────────────────────────────────────────────────────────

/// Явный конечный автомат поведения дрона (2 роли: гарнизон базы или активный отряд).
#[derive(Clone, Copy, PartialEq, Eq)]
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

/// Цель активного приказа отряда: точка арены, вражеский модуль или PvE-Аттрактор.
#[derive(Clone, Copy, PartialEq)]
pub enum SquadTarget {
    Point { x: f32, y: f32 },
    Entity {
        target_player_id: u32,
        slot: SlotId,
        last_x: f32,
        last_y: f32,
    },
    Attractor {
        attractor_id: u32,
        last_x: f32,
        last_y: f32,
    },
    Crystal {
        crystal_id: u32,
        last_x: f32,
        last_y: f32,
    },
}

/// Приказ отряда владельца (`had_drones` защищает свежевыданный приказ от немедленного сброса).
#[derive(Clone, Copy, PartialEq, Default)]
pub enum SquadOrder {
    #[default]
    None,
    Active {
        target: SquadTarget,
        had_drones: bool,
    },
}

impl SquadOrder {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Active { .. })
    }

    pub fn target(self) -> Option<SquadTarget> {
        match self {
            Self::None => None,
            Self::Active { target, .. } => Some(target),
        }
    }

    pub fn snapshot_xy(self) -> Option<(f32, f32)> {
        match self.target()? {
            SquadTarget::Point { x, y } => Some((x, y)),
            SquadTarget::Entity { last_x, last_y, .. }
            | SquadTarget::Attractor { last_x, last_y, .. }
            | SquadTarget::Crystal { last_x, last_y, .. } => Some((last_x, last_y)),
        }
    }

    /// Проверяет, нацелен ли отряд на сущность `target_id` (и опционально конкретный `slot`).
    pub(crate) fn is_targeting_entity(self, target_id: u32, slot: Option<SlotId>) -> bool {
        matches!(
            self,
            Self::Active {
                target: SquadTarget::Entity {
                    target_player_id,
                    slot: cur_slot,
                    ..
                },
                ..
            } if target_player_id == target_id && slot.is_none_or(|s| s == cur_slot)
        )
    }

    /// Проверяет, нацелен ли отряд на конкретный Аттрактор `id`.
    pub(crate) fn is_targeting_attractor(self, id: u32) -> bool {
        matches!(
            self,
            Self::Active {
                target: SquadTarget::Attractor { attractor_id, .. },
                ..
            } if attractor_id == id
        )
    }

    /// Проверяет, нацелен ли отряд на конкретный кристалл `id`.
    pub(crate) fn is_targeting_crystal(self, id: u32) -> bool {
        matches!(
            self,
            Self::Active {
                target: SquadTarget::Crystal { crystal_id, .. },
                ..
            } if crystal_id == id
        )
    }
}

/// Один живой дрон на арене.
#[derive(Clone, Copy)]
pub struct Drone {
    pub id: u32,
    pub owner_id: u32,
    /// Слот Казармы на базе владельца, к которой привязан этот дрон (для локального `supply`).
    pub barracks_slot: SlotId,
    pub kind: DroneKind,
    pub state: DroneState,
    pub x: f32,
    pub y: f32,
    /// Вектор затухающей отдачи после контактного удара или отталкивания от щита (px/с).
    pub recoil_vx: f32,
    pub recoil_vy: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub attack_cooldown_sec: f32,
    pub orbit_angle: f32,
}

/// Данные отряда уровня одного игрока (хранятся прямо в `PlayerBase`).
#[derive(Clone, Copy)]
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
        victim_is_hive: bool,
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

/// Одноразовое событие `hitscan`-выстрела (`weapon_type`: `0` Автопушка, `1` Плазма, `2` Осадная, `3` Стрелок).
#[derive(Clone, Copy)]
pub struct HitscanShotEvent {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: u8,
    pub owner_color: u8,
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
    pub reason: String,
}

/// Пятно «красного тумана» (зона активного боя, передаётся поверх тумана войны на миникарту).
#[derive(Clone, Copy)]
pub struct RedFogSpot {
    pub x: f32,
    pub y: f32,
    pub ttl_sec: f32,
}

/// Конечный автомат щита базы (исключает «вечный» иммунитет к давлению колец).
#[derive(Clone, Copy, PartialEq)]
pub enum BaseShield {
    None,
    /// Спавн-щит (`40` с при входе в комнату).
    Spawn { remaining_sec: f32 },
    /// Щит апа Ядра (`15` с) — также отключает давление колец для своих дронов.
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
pub struct PlayerCombat {
    pub shield: BaseShield,
    pub manual_focus: Option<TargetSlot>,
    pub last_attacked_sec: f32,
    pub hq_damage_by_player: BTreeMap<u32, f32>,
}

impl PlayerCombat {
    pub fn new(spawn_protection_sec: f32) -> Self {
        Self {
            shield: BaseShield::Spawn {
                remaining_sec: spawn_protection_sec,
            },
            manual_focus: None,
            last_attacked_sec: 999.0,
            hq_damage_by_player: BTreeMap::new(),
        }
    }

    pub fn has_shield(&self) -> bool {
        self.shield.is_active()
    }
}

/// Вид ресурса для клиентского эффекта частиц, летящих в HUD.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RewardKind {
    Energy,
    Essence,
}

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
pub struct Attractor {
    pub id: u32,
    /// Индекс кольца: `0` = Кольцо 1, `1` = Кольцо 2, `2` = Кольцо 3.
    pub ring: u8,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub telegraph_remaining_sec: f32,
    pub damage_by_player: BTreeMap<u32, f32>,
    pub last_hitter_id: Option<u32>,
}

impl Attractor {
    pub fn new(id: u32, ring: u8, x: f32, y: f32, balance: &BalanceConfig) -> Self {
        let cfg = &balance.pve.attractor;
        let ring_idx = (ring.min(2)) as usize;
        let max_hp = cfg.hp_by_ring[ring_idx];
        Self {
            id,
            ring: ring_idx as u8,
            x,
            y,
            radius: cfg.radius,
            hp: max_hp,
            max_hp,
            telegraph_remaining_sec: cfg.telegraph_sec,
            damage_by_player: BTreeMap::new(),
            last_hitter_id: None,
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

/// Хранилище и таймер спавна PvE-Аттракторов комнаты (`WorldState.attractors`).
pub struct AttractorState {
    pub items: Vec<Attractor>,
    pub(crate) next_id: u32,
    pub(crate) spawn_timer_sec: f32,
    pub(crate) world_seed: u64,
}

impl AttractorState {
    pub fn new(balance: &BalanceConfig, world_seed: u64) -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            spawn_timer_sec: balance.pve.attractor.initial_delay_sec,
            world_seed,
        }
    }
}

// ─── Энергетические кристаллы ─────────────────────────────────────────────────

/// Разрушаемый золотой кристалл (мелкий или редкий большой), дающий Энергию добившему.
#[derive(Clone, Copy)]
pub struct Crystal {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub is_large: bool,
    pub last_hitter_id: Option<u32>,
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
            last_hitter_id: None,
        }
    }
}

/// Хранилище и таймер респавна кристаллов комнаты (`WorldState.crystals`).
pub struct CrystalState {
    pub items: Vec<Crystal>,
    pub(crate) next_id: u32,
    pub(crate) spawn_timer_sec: f32,
    pub(crate) world_seed: u64,
}

impl CrystalState {
    /// Создаёт и сразу предзаполняет поле кристаллов равномерно по всей площади арены.
    pub fn new(balance: &BalanceConfig, world_seed: u64) -> Self {
        let cfg = &balance.pve.crystal;
        let mut state = Self {
            items: Vec::with_capacity(cfg.max_active),
            next_id: 1,
            spawn_timer_sec: cfg.spawn_interval_sec,
            world_seed,
        };
        state.prefill(balance);
        state
    }

    fn prefill(&mut self, balance: &BalanceConfig) {
        let cfg = &balance.pve.crystal;
        let max_r = (balance.world.map_radius - cfg.large_radius - 20.0).max(100.0);
        let min_spacing_sq = cfg.min_spacing * cfg.min_spacing;
        let mut seed = super::state::mix_seed(self.world_seed ^ 0x4528_21E6_38D0_1377);
        let max_attempts = cfg.max_active * 8;

        for _ in 0..max_attempts {
            if self.items.len() >= cfg.max_active {
                break;
            }
            // Равномерное распределение по площади круга: `r = sqrt(u) * max_r`.
            let r = super::state::next_unit_f32(&mut seed).sqrt() * max_r;
            let angle = super::state::next_unit_f32(&mut seed) * std::f32::consts::TAU;
            let x = r * angle.cos();
            let y = r * angle.sin();
            if self
                .items
                .iter()
                .any(|c| (c.x - x).powi(2) + (c.y - y).powi(2) < min_spacing_sq)
            {
                continue;
            }
            let is_large = super::state::next_unit_f32(&mut seed) < cfg.large_chance;
            let id = self.next_id;
            self.next_id += 1;
            self.items.push(Crystal::new(id, x, y, is_large, balance));
        }
    }
}
