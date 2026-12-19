//! Чистый контейнер состояния игровой комнаты (`WorldState`) и участника (`PlayerBase`).
//! Опирается на docs/architecture.md §5 и §7:
//! не импортирует доменные системы (`movement`, `drone`, `combat`, `pve`, `ai`, `tick`, `command`).
//! Исполнение команд живёт в `crate::command`, фазы тика — в `crate::tick`.

use std::collections::BTreeMap;

use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::economy::EconomyState;
use crate::types::ParticipantKind;

use super::entities::{
    AttractorState, BaseMotion, CombatState, CrystalState, DronesState, PlayerCombat,
    RewardBurstEvent, RewardKind, SquadState,
};
use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;
/// Доменная соль потока случайности мира (первые 64 бита дробной части числа π).
const WORLD_SALT: u64 = 0x243F_6A88_85A3_08D3;

/// Состояние одной базы участника: идентификация, координаты и доменные агрегаты.
/// Чисто сетевое поле `last_ack_seq` намеренно вынесено в `stratio-game`.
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

    /// Единая точка начисления боевых и PvE-наград: Энергия идёт сверх потолка генераторов,
    /// а при положительной Энергии/Эссенции пишется `RewardBurstEvent` для клиентских частиц в HUD.
    pub(crate) fn grant_reward(
        &mut self,
        x: f32,
        y: f32,
        energy: f32,
        essence: f32,
        score: f32,
        bursts: &mut Vec<RewardBurstEvent>,
    ) {
        if energy > 0.0 {
            self.economy.add_bonus_energy(energy);
            bursts.push(RewardBurstEvent {
                player_id: self.id,
                x,
                y,
                kind: RewardKind::Energy,
                amount: energy,
            });
        }
        if essence > 0.0 {
            self.economy.add_essence(essence);
            bursts.push(RewardBurstEvent {
                player_id: self.id,
                x,
                y,
                kind: RewardKind::Essence,
                amount: essence,
            });
        }
        if score > 0.0 {
            self.score += score;
        }
    }
}

/// Системное действие жизненного цикла комнаты, недоступное обычным игрокам (`docs/architecture.md` §9).
pub enum RoomAction {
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
    pub crystals: CrystalState,
}

impl WorldState {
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
            combat: CombatState::default(),
            attractors: AttractorState::new(balance, world_seed),
            crystals: CrystalState::new(balance, world_seed),
        }
    }

    pub(crate) fn next_player_id(&self) -> u32 {
        self.next_player_id
    }

    pub(crate) fn world_seed(&self) -> u64 {
        self.world_seed
    }

    /// Добавляет нового живого игрока в комнату со спавн-щитом `40` с и возвращает `player_id`.
    pub fn add_player(&mut self, nickname: String, balance: &BalanceConfig) -> Option<u32> {
        self.spawn_base(nickname, ParticipantKind::Human, balance)
    }

    /// Общий спавн базы (человека, PvP-бота или Улья) по спирали подсолнуха в Кольце 1.
    /// Лимит `max_players` считается только по игрокам и PvP-ботам (3 системных Улья слоты не отъедают).
    pub(crate) fn spawn_base(
        &mut self,
        nickname: String,
        kind: ParticipantKind,
        balance: &BalanceConfig,
    ) -> Option<u32> {
        if kind != ParticipantKind::Hive {
            let active_players = self.bases.values().filter(|b| !b.is_hive()).count();
            if active_players >= balance.world.max_players {
                return None;
            }
        }

        let mut existing_centers: Vec<(f32, f32)> =
            self.bases.values().map(|b| (b.x, b.y)).collect();
        existing_centers.extend(self.attractors.items.iter().map(|a| (a.x, a.y)));
        let player_id = self.next_player_id;
        self.next_player_id += 1;

        let event_key = ((self.tick as u64) << 32) | (player_id as u64);
        let seed = mix_seed(self.world_seed ^ event_key);
        let (x, y) = spawn::pick_spawn_point(
            &self.spawn_anchors,
            &existing_centers,
            balance.world.hex_size,
            seed,
        );
        let color_id = ((player_id - 1) % (PLAYER_COLOR_COUNT as u32)) as u8;
        // Убираем кристаллы прямо под новой базой (`zone_base_radius + 20`), оставляя ближайшие в радиусе Турели.
        let clear_r = balance.world.zone_base_radius + 20.0;
        let clear_r_sq = clear_r * clear_r;
        self.crystals
            .items
            .retain(|c| (c.x - x).powi(2) + (c.y - y).powi(2) > clear_r_sq);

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
                squad: SquadState::default(),
                combat: PlayerCombat::new(balance.world.spawn_protection_sec),
                score: 0.0,
                kills: 0,
                buildings_destroyed: 0,
                survival_sec: 0.0,
            },
        );
        Some(player_id)
    }
}

/// Детерминированный 64-битный миксер (`SplitMix64`) с лавинным эффектом.
pub fn mix_seed(mut z: u64) -> u64 {
    next_u64(&mut z)
}

/// Один шаг детерминированного ГПСЧ `SplitMix64` (единый для `pve` и `ai`, вместо 3 копий).
pub fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Псевдослучайное число в полуинтервале `[0.0, 1.0)` из старших 24 бит `SplitMix64`.
pub fn next_unit_f32(state: &mut u64) -> f32 {
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}
