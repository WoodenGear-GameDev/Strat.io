//! Чистый контейнер состояния игровой комнаты (`WorldState`) и участника (`PlayerBase`).
//! Опирается на docs/architecture.md §5 и §7:
//! не импортирует доменные системы (`movement`, `drone`, `combat`, `pve`, `ai`, `tick`, `command`).
//! Исполнение команд живёт в `crate::command`, фазы тика — в `crate::tick`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::economy::EconomyState;
use crate::spatial::{self, SpatialScratch};
use crate::types::ParticipantKind;
use stratio_types::RewardKind;

use super::entities::{
    AttractorState, BaseMotion, CombatState, CrystalState, DronesState, PlayerCombat,
    RewardBurstEvent, SquadState,
};
use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;

/// Состояние одной базы участника: идентификация, координаты и доменные агрегаты.
/// Чисто сетевое поле `last_ack_seq` намеренно вынесено в `stratio-game`.
#[derive(Serialize, Deserialize)]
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
    /// Клиент находится в режиме прицеливания Гиперпрыжка (пауза турелей и казарм).
    pub teleport_aiming: bool,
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

    /// Единый флаг паузы траты энергии турелями и казармами (прицеливание или зарядка Гиперпрыжка).
    pub fn is_energy_paused(&self) -> bool {
        self.teleport_aiming || self.motion.is_teleporting()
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
}

/// Авторитетное состояние одной игровой комнаты (`room_id = 0` на старте).
#[derive(Serialize, Deserialize)]
pub struct WorldState {
    pub tick: u32,
    pub(crate) rng: u64,
    next_player_id: u32,
    #[serde(skip)]
    spawn_anchors: Vec<SpawnPoint>,
    pub bases: BTreeMap<u32, PlayerBase>,
    pub drones: DronesState,
    #[serde(skip)]
    pub combat: CombatState,
    pub attractors: AttractorState,
    pub crystals: CrystalState,
    #[serde(skip)]
    pub(crate) spatial: SpatialScratch,
}

impl WorldState {
    /// Создаёт пустую комнату с заданным детерминированным сидом матча `match_seed`
    /// и предвычисляет якорные точки спирали подсолнуха в Кольце 1.
    pub fn with_seed(balance: &BalanceConfig, match_seed: u64) -> Self {
        let w = &balance.world;
        let spawn_anchors = spawn::generate_sunflower_points(
            spawn::SPAWN_POINTS_COUNT,
            w.spawn_min_radius,
            w.spawn_max_radius,
        );
        let mut rng = match_seed;
        arena::next_u64(&mut rng);
        let attractors = AttractorState::new(balance);
        let crystals = CrystalState::new(balance, &mut rng);
        let spatial = SpatialScratch::new(w.map_radius, spatial::SPATIAL_CELL_SIZE);
        Self {
            tick: 0,
            rng,
            next_player_id: 1,
            spawn_anchors,
            bases: BTreeMap::new(),
            drones: DronesState::new(),
            combat: CombatState::default(),
            attractors,
            crystals,
            spatial,
        }
    }

    /// Восстанавливает несериализуемые кэши (`spawn_anchors`, `spatial`) после десериализации мира.
    pub fn restore_transient(&mut self, balance: &BalanceConfig) {
        let w = &balance.world;
        self.spawn_anchors = spawn::generate_sunflower_points(
            spawn::SPAWN_POINTS_COUNT,
            w.spawn_min_radius,
            w.spawn_max_radius,
        );
        self.spatial = SpatialScratch::new(w.map_radius, spatial::SPATIAL_CELL_SIZE);
    }

    /// Добавляет нового живого игрока в комнату со спавн-щитом `18` с и возвращает `player_id`.
    pub fn add_player(&mut self, nickname: String, balance: &BalanceConfig) -> Option<u32> {
        self.spawn_base(nickname, ParticipantKind::Human, balance)
    }

    /// Общий спавн базы (человека или PvP-бота) по спирали подсолнуха в Кольце 1.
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

        let (x, y) = spawn::pick_spawn_point(
            &self.spawn_anchors,
            &existing_centers,
            balance.world.hex_size,
            &mut self.rng,
        );
        let color_id = ((player_id - 1) % (PLAYER_COLOR_COUNT as u32)) as u8;
        // Убираем кристаллы прямо под новой базой (`zone_radius + 20`), оставляя ближайшие в радиусе Турели.
        let clear_r = arena::zone_radius(1, balance) + 20.0;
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
                teleport_aiming: false,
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
