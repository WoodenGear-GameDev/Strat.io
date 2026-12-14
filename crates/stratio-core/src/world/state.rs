//! Тонкий контейнер композиции игровой комнаты (`WorldState`) и ядро участника (`PlayerBase`).
//! Доменные типы и логика вынесены по фичам (`movement`, `drone`, `combat`, `attractor`),
//! а оркестратор фаз тика живёт в `crate::tick::step_tick`.

use std::collections::BTreeMap;

use crate::ai;
use crate::attractor::AttractorState;
use crate::building::{self, ActionError, BaseGrid, BuildingKind, SlotId};
use crate::combat::{self, BaseShield, CombatState, PlayerCombat};
use crate::config::BalanceConfig;
use crate::drone::{DronesState, SquadState};
use crate::economy::EconomyState;
use crate::movement::BaseMotion;

use super::command::{self, GameCommand};
use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;
/// Дефолтный сид комнаты для `WorldState::new` (обратная совместимость без явного сида).
const DEFAULT_WORLD_SEED: u64 = 1;
/// Доменная соль потока случайности мира (первые 64 бита дробной части числа π).
const WORLD_SALT: u64 = 0x243F_6A88_85A3_08D3;

/// Тип участника в комнате: живой игрок, PvP-бот или системная база Улья.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    Human,
    Bot,
    Hive,
}

/// Состояние одной базы игрока: ядро участника + по одному доменному полю каждой фичи.
pub struct PlayerBase {
    pub id: u32,
    pub kind: ParticipantKind,
    pub nickname: String,
    pub color_id: u8,
    pub x: f32,
    pub y: f32,
    pub grid: BaseGrid,
    pub economy: EconomyState,
    pub motion: BaseMotion,
    pub squad: SquadState,
    pub combat: PlayerCombat,
    pub last_ack_seq: u32,
    pub score: f32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub survival_sec: f32,
}

impl PlayerBase {
    pub fn is_human(&self) -> bool {
        self.kind == ParticipantKind::Human
    }

    pub fn is_bot(&self) -> bool {
        self.kind == ParticipantKind::Bot
    }

    pub fn is_hive(&self) -> bool {
        self.kind == ParticipantKind::Hive
    }
}

/// Системное действие жизненного цикла комнаты, недоступное обычным игрокам (`docs/architecture.md` §9).
pub enum RoomAction {
    SpawnAttractor { ring: u8, x: f32, y: f32 },
    SpawnBot { nickname: String },
    DespawnBot { player_id: u32 },
    SpawnHive { slot_index: u8 },
}

/// Авторитетное состояние одной игровой комнаты (`room_id = 0` на старте).
pub struct WorldState {
    pub tick: u32,
    world_seed: u64,
    next_player_id: u32,
    spawn_anchors: Vec<SpawnPoint>,
    pub bases: BTreeMap<u32, PlayerBase>,
    pub drones: DronesState,
    pub combat: CombatState,
    pub attractors: AttractorState,
}

impl WorldState {
    /// Создаёт пустую комнату с дефолтным сидом (`DEFAULT_WORLD_SEED`).
    pub fn new(balance: &BalanceConfig) -> Self {
        Self::with_seed(balance, DEFAULT_WORLD_SEED)
    }

    /// Создаёт пустую комнату с заданным детерминированным сидом матча `match_seed`
    /// и предвычисляет якорные точки спирали подсолнуха в Кольце 1.
    pub fn with_seed(balance: &BalanceConfig, match_seed: u64) -> Self {
        let w = &balance.world;
        let spawn_anchors =
            spawn::generate_sunflower_points(w.spawn_points_count, w.spawn_min_radius, w.spawn_max_radius);
        let world_seed = mix_seed(match_seed ^ WORLD_SALT);
        Self {
            tick: 0,
            world_seed,
            next_player_id: 1,
            spawn_anchors,
            bases: BTreeMap::new(),
            drones: DronesState::new(),
            combat: CombatState::new(),
            attractors: AttractorState::new(balance, world_seed),
        }
    }

    pub(crate) fn next_player_id(&self) -> u32 {
        self.next_player_id
    }

    /// Возвращает базовый детерминированный сид комнаты для внутренних систем (`ai::hive`).
    pub(crate) fn world_seed(&self) -> u64 {
        self.world_seed
    }

    /// Исполняет одну игровую команду участника (`GameCommand`) в Фазе 1 тика.
    pub fn apply_command(
        &mut self,
        player_id: u32,
        cmd: GameCommand,
        balance: &BalanceConfig,
    ) -> bool {
        command::apply_command(self, player_id, cmd, balance)
    }

    /// Исполняет системное действие жизненного цикла комнаты (`RoomAction`).
    pub fn apply_room_action(&mut self, action: RoomAction, balance: &BalanceConfig) {
        match action {
            RoomAction::SpawnAttractor { ring, x, y } => {
                self.attractors.spawn(ring, x, y, balance);
            }
            RoomAction::SpawnBot { nickname } => {
                self.spawn_base(nickname, ParticipantKind::Bot, balance);
            }
            RoomAction::DespawnBot { player_id } => {
                if self.bases.get(&player_id).is_some_and(|b| b.is_bot()) {
                    self.remove_player(player_id);
                }
            }
            RoomAction::SpawnHive { slot_index } => {
                ai::hive::spawn_hive(self, slot_index, balance);
            }
        }
    }

    /// Добавляет нового живого игрока в комнату со спавн-щитом `40` с и возвращает `player_id`.
    pub fn add_player(&mut self, nickname: String, balance: &BalanceConfig) -> Option<u32> {
        self.spawn_base(nickname, ParticipantKind::Human, balance)
    }

    /// Общий спавн базы (человека, PvP-бота или Улья) по спирали подсолнуха в Кольце 1.
    pub(crate) fn spawn_base(
        &mut self,
        nickname: String,
        kind: ParticipantKind,
        balance: &BalanceConfig,
    ) -> Option<u32> {
        if self.bases.len() >= balance.world.max_players {
            return None;
        }

        let mut existing_centers: Vec<(f32, f32)> =
            self.bases.values().map(|b| (b.x, b.y)).collect();
        existing_centers.extend(self.attractors.items.iter().map(|a| (a.x, a.y)));
        let player_id = self.next_player_id;
        self.next_player_id += 1;

        // Упаковываем 32-битный `tick` в верхнюю половину `u64`, а `player_id` — в нижнюю,
        // чтобы разные пары `(tick, player_id)` не пересекались по битам и не схлопывались при XOR.
        let event_key = ((self.tick as u64) << 32) | (player_id as u64);
        let seed = mix_seed(self.world_seed ^ event_key);
        let (x, y) = spawn::pick_spawn_point(
            &self.spawn_anchors,
            &existing_centers,
            balance.world.hex_size,
            seed,
        );
        let color_id = ((player_id - 1) % (PLAYER_COLOR_COUNT as u32)) as u8;

        self.bases.insert(
            player_id,
            PlayerBase {
                id: player_id,
                kind,
                nickname,
                color_id,
                x,
                y,
                grid: BaseGrid::new(balance),
                economy: EconomyState::new(balance),
                motion: BaseMotion::Idle,
                squad: SquadState::new(),
                combat: PlayerCombat::new(balance.world.spawn_protection_sec),
                last_ack_seq: 0,
                score: 0.0,
                kills: 0,
                buildings_destroyed: 0,
                survival_sec: 0.0,
            },
        );
        Some(player_id)
    }

    /// Удаляет участника и его дронов из комнаты и сбрасывает чужой фокус/приказы по его базе.
    pub fn remove_player(&mut self, player_id: u32) {
        self.bases.remove(&player_id);
        self.drones.remove_player_drones(player_id);
        combat::retarget_attackers(&mut self.bases, player_id, None, None, None);
    }

    /// Улучшает модуль в слоте `slot`; при апе Ядра автоматически включает щит `15` с.
    pub fn upgrade_module(
        &mut self,
        player_id: u32,
        slot: SlotId,
        balance: &BalanceConfig,
    ) -> Result<BuildingKind, ActionError> {
        let Some(base) = self.bases.get_mut(&player_id) else {
            return Err(ActionError::InvalidSlot);
        };
        let kind = building::upgrade(&mut base.grid, &mut base.economy, slot, balance)?;
        if kind == BuildingKind::Hq {
            base.combat.shield = BaseShield::HqUpgrade {
                remaining_sec: balance.world.hq_upgrade_shield_sec,
            };
        }
        Ok(kind)
    }

    /// Добровольно продаёт модуль игрока и очищает чужой фокус/приказы по проданному слоту.
    pub fn sell_building(
        &mut self,
        player_id: u32,
        slot: SlotId,
        balance: &BalanceConfig,
    ) -> Result<(), ActionError> {
        let Some(base) = self.bases.get_mut(&player_id) else {
            return Err(ActionError::InvalidSlot);
        };
        let pos = combat::building_world_pos(base, slot, balance.world.hex_size);
        building::sell(&mut base.grid, &mut base.economy, slot, balance)?;
        combat::retarget_attackers(&mut self.bases, player_id, Some(slot), None, Some(pos));
        Ok(())
    }

    /// Продвигает мир на один фиксированный тик (`dt_sec = 0.05` с на `20` Гц).
    pub fn step_tick(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        crate::tick::step_tick(self, dt_sec, balance);
    }
}

/// Детерминированный 64-битный миксер (`SplitMix64`) с лавинным эффектом.
/// Превращает последовательные сиды (`1, 2, 3, ...`) в независимые псевдослучайные числа
/// без обращения к системному времени ОС и без внешних крейтов.
pub fn mix_seed(mut z: u64) -> u64 {
    // `wrapping_add` / `wrapping_mul` выполняют арифметику по модулю 2^64 без паники в debug-сборке.
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
