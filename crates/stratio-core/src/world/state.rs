//! Состояние одной игровой комнаты (`WorldState`) и конечные автоматы `PlayerBase`.
//! Опирается на docs/architecture.md §5–§8: 6-фазный цикл тика `20` Гц.

use std::collections::HashMap;

use crate::building::{self, ActionError, BaseGrid, BuildingKind, SlotId};
use crate::combat::{self, GameOverEvent, HitscanShotEvent, MeleeHitEvent, RedFogSpot, TargetSlot};
use crate::config::BalanceConfig;
use crate::drone::{self, Drone, DroneState, SquadOrder, SquadTarget};
use crate::economy::EconomyState;
use crate::movement::{self, BaseDisk};

use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;

/// Конечный автомат щита базы (исключает «вечный» иммунитет к давлению колец после истечения щита).
#[derive(Clone, Copy, PartialEq)]
pub enum BaseShield {
    None,
    /// Спавн-щит (`40` с при входе в комнату).
    Spawn { remaining_sec: f32 },
    /// Щит апа Ядра (`15` с) — на время действия также отключает давление колец для своих дронов.
    HqUpgrade { remaining_sec: f32 },
}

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

/// Полное состояние одной базы игрока в комнате.
pub struct PlayerBase {
    pub id: u32,
    pub nickname: String,
    pub color_id: u8,
    pub x: f32,
    pub y: f32,
    pub grid: BaseGrid,
    pub economy: EconomyState,
    pub last_ack_seq: u32,
    pub auto_reinforce: bool,
    pub squad_order: SquadOrder,
    pub shield: BaseShield,
    pub motion: BaseMotion,
    /// Ручной фокус турелей и гарнизона на вражеском модуле (`SetFocus`).
    pub manual_focus: Option<TargetSlot>,
    /// Сколько секунд прошло с последней атаки врага по зданию этой базы.
    pub last_attacked_sec: f32,
    pub score: f32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub survival_sec: f32,
}

/// Авторитетное состояние одной игровой комнаты (`room_id = 0` на старте).
pub struct WorldState {
    tick: u32,
    next_player_id: u32,
    next_drone_id: u32,
    spawn_anchors: Vec<SpawnPoint>,
    bases: HashMap<u32, PlayerBase>,
    drones: Vec<Drone>,
    red_fog: Vec<RedFogSpot>,
    last_hitscan_shots: Vec<HitscanShotEvent>,
    last_melee_hits: Vec<MeleeHitEvent>,
    last_game_overs: Vec<GameOverEvent>,
}

impl BaseShield {
    /// Возвращает `true`, если на базе активен любой защитный щит.
    pub fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Возвращает `true`, если для дронов этой базы временно отключено давление внутренних колец.
    pub fn is_ring_pressure_immune(self) -> bool {
        matches!(self, Self::HqUpgrade { .. })
    }

    /// Уменьшает таймер активного щита на `dt_sec` и переводит его в `None` при истечении.
    pub fn tick(&mut self, dt_sec: f32) {
        match self {
            Self::None => {}
            Self::Spawn { remaining_sec } | Self::HqUpgrade { remaining_sec } => {
                *remaining_sec -= dt_sec;
                if *remaining_sec <= 0.0 {
                    *self = Self::None;
                }
            }
        }
    }

    /// Возвращает `(remaining_sec, is_upgrade)` для сетевого снимка `BaseSnapshot`.
    pub fn snapshot_info(self) -> Option<(f32, bool)> {
        match self {
            Self::None => None,
            Self::Spawn { remaining_sec } => Some((remaining_sec, false)),
            Self::HqUpgrade { remaining_sec } => Some((remaining_sec, true)),
        }
    }
}

impl PlayerBase {
    /// Улучшает модуль в слоте `slot`; при апе Ядра автоматически включает щит `15` с
    /// внутри `stratio-core` (единое правило и для людей, и для будущих ботов Трека C).
    pub fn upgrade_module(
        &mut self,
        slot: SlotId,
        balance: &BalanceConfig,
    ) -> Result<BuildingKind, ActionError> {
        let kind = building::upgrade(&mut self.grid, &mut self.economy, slot, balance)?;
        if kind == BuildingKind::Hq {
            self.shield = BaseShield::HqUpgrade {
                remaining_sec: balance.world.hq_upgrade_shield_sec,
            };
        }
        Ok(kind)
    }
}

impl WorldState {
    /// Создаёт пустую комнату и предвычисляет якорные точки спирали подсолнуха в Кольце 1.
    pub fn new(balance: &BalanceConfig) -> Self {
        let world = &balance.world;
        let spawn_anchors = spawn::generate_sunflower_points(
            world.spawn_points_count,
            world.spawn_min_radius,
            world.spawn_max_radius,
        );
        Self {
            tick: 0,
            next_player_id: 1,
            next_drone_id: 1,
            spawn_anchors,
            bases: HashMap::new(),
            drones: Vec::new(),
            red_fog: Vec::new(),
            last_hitscan_shots: Vec::new(),
            last_melee_hits: Vec::new(),
            last_game_overs: Vec::new(),
        }
    }

    pub fn tick(&self) -> u32 {
        self.tick
    }

    pub fn bases(&self) -> &HashMap<u32, PlayerBase> {
        &self.bases
    }

    pub fn base_mut(&mut self, player_id: u32) -> Option<&mut PlayerBase> {
        self.bases.get_mut(&player_id)
    }

    pub fn drones(&self) -> &[Drone] {
        &self.drones
    }

    pub fn red_fog(&self) -> &[RedFogSpot] {
        &self.red_fog
    }

    pub fn last_hitscan_shots(&self) -> &[HitscanShotEvent] {
        &self.last_hitscan_shots
    }

    pub fn last_melee_hits(&self) -> &[MeleeHitEvent] {
        &self.last_melee_hits
    }

    pub fn take_game_overs(&mut self) -> Vec<GameOverEvent> {
        std::mem::take(&mut self.last_game_overs)
    }

    /// Добавляет нового игрока в комнату со спавн-щитом `40` с и возвращает `player_id`.
    pub fn add_player(&mut self, nickname: String, balance: &BalanceConfig) -> Option<u32> {
        if self.bases.len() >= balance.world.max_players {
            return None;
        }

        let existing_centers: Vec<(f32, f32)> =
            self.bases.values().map(|b| (b.x, b.y)).collect();
        let player_id = self.next_player_id;
        self.next_player_id += 1;

        let seed = (player_id as u64).wrapping_mul(2654435761) ^ (self.tick as u64);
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
                nickname,
                color_id,
                x,
                y,
                grid: BaseGrid::new(balance),
                economy: EconomyState::new(balance),
                last_ack_seq: 0,
                auto_reinforce: false,
                squad_order: SquadOrder::None,
                shield: BaseShield::Spawn {
                    remaining_sec: balance.world.spawn_protection_sec,
                },
                motion: BaseMotion::Idle,
                manual_focus: None,
                last_attacked_sec: 999.0,
                score: 0.0,
                kills: 0,
                buildings_destroyed: 0,
                survival_sec: 0.0,
            },
        );
        Some(player_id)
    }

    /// Удаляет базу и всех дронов игрока с арены и очищает чужой фокус/приказы по этой базе.
    pub fn remove_player(&mut self, player_id: u32) {
        self.bases.remove(&player_id);
        self.drones.retain(|d| d.owner_id != player_id);
        combat::retarget_attackers(&mut self.bases, player_id, None, None, None);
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

    /// Задаёт точку цели отряда игрока и переводит всех его дронов в `DroneState::SquadTransit`.
    pub fn order_squad_point(
        &mut self,
        player_id: u32,
        x: f32,
        y: f32,
        balance: &BalanceConfig,
    ) {
        let Some(base) = self.bases.get(&player_id) else {
            return;
        };
        let r_dock = drone::dock_radius(base.grid.welzl().radius, balance);
        if (x - base.x).hypot(y - base.y) <= r_dock {
            self.recall_squad_home(player_id);
            return;
        }
        self.assign_squad_target(player_id, SquadTarget::Point { x, y });
    }

    /// Задаёт целью отряда конкретный вражеский модуль `(target_player_id, slot)`.
    pub fn order_squad_entity(
        &mut self,
        player_id: u32,
        target_player_id: u32,
        slot: SlotId,
        balance: &BalanceConfig,
    ) {
        if player_id == target_player_id {
            return;
        }
        let Some(tb) = self.bases.get(&target_player_id) else {
            return;
        };
        if !tb.grid.has_building(slot) {
            return;
        }
        let (tx, ty) = combat::building_world_pos(tb, slot, balance.world.hex_size);
        self.assign_squad_target(
            player_id,
            SquadTarget::Entity {
                target_player_id,
                slot,
                last_x: tx,
                last_y: ty,
            },
        );
    }

    pub fn set_auto_reinforce(&mut self, player_id: u32, enabled: bool) {
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.auto_reinforce = enabled;
        }
    }

    pub fn recall_squad_home(&mut self, player_id: u32) {
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.squad_order = SquadOrder::None;
        }
        for d in &mut self.drones {
            if d.owner_id == player_id {
                d.state = DroneState::Garrison;
            }
        }
    }

    /// Задаёт точку движения базы на Движках (`BaseMove`), игнорируется во время зарядки телепорта
    /// и зажимается в допустимую область кольца/арены.
    pub fn set_base_move(&mut self, player_id: u32, x: f32, y: f32, balance: &BalanceConfig) {
        let Some(base) = self.bases.get_mut(&player_id) else {
            return;
        };
        if matches!(base.motion, BaseMotion::Teleporting { .. }) {
            return;
        }
        let (cx, cy) = movement::clamp_base_target(x, y, base.grid.hq_level(), balance);
        base.motion = BaseMotion::MoveTo { x: cx, y: cy };
    }

    /// Задаёт ручной фокус огня турелям и гарнизону (`SetFocus`).
    pub fn set_manual_focus(&mut self, player_id: u32, target_player_id: u32, slot: SlotId) {
        if player_id == target_player_id {
            return;
        }
        let valid = self
            .bases
            .get(&target_player_id)
            .is_some_and(|tb| tb.grid.has_building(slot));
        if !valid {
            return;
        }
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.manual_focus = Some(TargetSlot {
                owner_id: target_player_id,
                slot,
            });
        }
    }

    /// Пытается запустить зарядку Гиперпрыжка (`1.05` с): проверяет обзор, клиренсы и Энергию,
    /// списывает цену, немедленно сбрасывает щит и переводит `motion` в `BaseMotion::Teleporting`.
    pub fn start_teleport(
        &mut self,
        player_id: u32,
        to_x: f32,
        to_y: f32,
        balance: &BalanceConfig,
    ) -> Result<(), ActionError> {
        let Some(base) = self.bases.get(&player_id) else {
            return Err(ActionError::InvalidSlot);
        };
        if matches!(base.motion, BaseMotion::Teleporting { .. }) {
            return Err(ActionError::InvalidSlot);
        }

        let vision = movement::collect_player_vision(
            player_id,
            base.x,
            base.y,
            &base.grid,
            &self.drones,
            balance,
        );
        let mut all_disks = Vec::new();
        for (&id, other) in &self.bases {
            if id != player_id {
                all_disks.extend(movement::collect_base_disks(
                    id,
                    other.x,
                    other.y,
                    &other.grid,
                    balance,
                ));
            }
        }
        if !movement::can_teleport_to(player_id, &base.grid, to_x, to_y, &vision, &all_disks, balance)
        {
            return Err(ActionError::InvalidSlot);
        }

        let cost = movement::teleport_cost(&base.grid, base.x, base.y, to_x, to_y, balance);
        let Some(base_mut) = self.bases.get_mut(&player_id) else {
            return Err(ActionError::InvalidSlot);
        };
        if base_mut.economy.energy < cost {
            return Err(ActionError::NotEnoughResources);
        }

        base_mut.economy.energy -= cost;
        base_mut.shield = BaseShield::None;
        base_mut.motion = BaseMotion::Teleporting {
            target_x: to_x,
            target_y: to_y,
            remaining_sec: balance.world.teleport_charge_sec,
        };
        Ok(())
    }

    /// Продвигает мир на один фиксированный тик (`dt_sec = 0.05` с на `20` Гц).
    pub fn step_tick(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        self.tick = self.tick.wrapping_add(1);
        self.last_hitscan_shots.clear();
        self.last_melee_hits.clear();

        // Фаза 2: таймеры, щиты, экономика, ремонты, руины и спавн Казарм.
        for base in self.bases.values_mut() {
            base.survival_sec += dt_sec;
            base.shield.tick(dt_sec);
            base.last_attacked_sec = (base.last_attacked_sec + dt_sec).min(999.0);

            base.economy.step_income(&base.grid, balance, dt_sec);
            building::step_repairs(&mut base.grid, dt_sec);
            building::step_ruins(&mut base.grid, dt_sec);
            drone::step_barracks_spawns(
                base.id,
                base.x,
                base.y,
                &mut base.grid,
                &mut base.economy,
                base.auto_reinforce,
                base.squad_order,
                &mut self.drones,
                &mut self.next_drone_id,
                dt_sec,
                balance,
            );
        }

        // Фаза 3: движение баз (Движки, гравитация колец, Гиперпрыжок, скольжение дисками) и дронов.
        self.step_base_movements(dt_sec, balance);
        drone::step_drones(&mut self.drones, &self.bases, dt_sec, balance);

        let shielded: Vec<(u32, f32, f32, f32)> = self
            .bases
            .values()
            .filter(|b| b.shield.is_active())
            .map(|b| (b.id, b.x, b.y, movement::zone_radius(b.grid.hq_level(), balance)))
            .collect();
        movement::push_drones_out_of_shields(&mut self.drones, &shielded, balance);

        // Фаза 4: бой (`hitscan` + контактный `melee`).
        let (shots, mut hits) = combat::step_hitscan(&mut self.bases, &mut self.drones, dt_sec, balance);
        let (melee_events, melee_hits) =
            combat::step_melee(&mut self.bases, &mut self.drones, dt_sec, balance);
        hits.extend(melee_hits);
        self.last_hitscan_shots = shots;
        self.last_melee_hits = melee_events;

        // Фаза 5: разрушения, каскад, награды, смерть Ядра и автосброс пустого отряда.
        let game_overs = combat::resolve_destructions(
            &mut self.bases,
            &mut self.drones,
            &hits,
            &mut self.red_fog,
            dt_sec,
            balance,
        );
        self.last_game_overs.extend(game_overs);

        for base in self.bases.values_mut() {
            let has_squad = self
                .drones
                .iter()
                .any(|d| d.owner_id == base.id && d.state.is_squad());
            match &mut base.squad_order {
                SquadOrder::None => {}
                SquadOrder::Active { had_drones, .. } => {
                    if has_squad {
                        *had_drones = true;
                    } else if !base.auto_reinforce && *had_drones {
                        base.squad_order = SquadOrder::None;
                    }
                }
            }
        }
    }

    fn assign_squad_target(&mut self, player_id: u32, target: SquadTarget) {
        let mut had_drones = false;
        for d in &mut self.drones {
            if d.owner_id == player_id {
                d.state = DroneState::SquadTransit;
                had_drones = true;
            }
        }
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.squad_order = SquadOrder::Active { target, had_drones };
        }
    }

    fn step_base_movements(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        let ids: Vec<u32> = self.bases.keys().copied().collect();

        // 1. Автомат движения базы (`Teleporting` / `MoveTo` / `Idle`) и гравитация колец.
        for id in ids {
            let Some(base) = self.bases.get_mut(&id) else {
                continue;
            };
            let old_x = base.x;
            let old_y = base.y;
            let hq_level = base.grid.hq_level();
            let zr = movement::zone_radius(hq_level, balance);

            match base.motion {
                BaseMotion::Teleporting {
                    target_x,
                    target_y,
                    remaining_sec,
                } => {
                    movement::pull_patrol_for_teleport(
                        id,
                        base.x,
                        base.y,
                        &mut self.drones,
                        dt_sec,
                        balance,
                    );
                    let next_sec = remaining_sec - dt_sec;
                    if next_sec <= 0.0 {
                        let dx = target_x - base.x;
                        let dy = target_y - base.y;
                        base.x = target_x;
                        base.y = target_y;
                        base.motion = BaseMotion::Idle;
                        base.manual_focus = None;
                        movement::carry_patrol_drones(id, old_x, old_y, dx, dy, zr, &mut self.drones);
                    } else {
                        base.motion = BaseMotion::Teleporting {
                            target_x,
                            target_y,
                            remaining_sec: next_sec,
                        };
                    }
                    continue;
                }
                BaseMotion::MoveTo { x: tx, y: ty } => {
                    let speed = movement::base_move_speed(&base.grid, balance);
                    if speed <= 0.0 {
                        base.motion = BaseMotion::Idle;
                    } else if movement::step_base_move(&mut base.x, &mut base.y, tx, ty, speed, dt_sec)
                    {
                        base.motion = BaseMotion::Idle;
                    }
                }
                BaseMotion::Idle => {}
            }

            movement::step_mass_gravity(&mut base.x, &mut base.y, hq_level, dt_sec, balance);

            let total_dx = base.x - old_x;
            let total_dy = base.y - old_y;
            movement::carry_patrol_drones(id, old_x, old_y, total_dx, total_dy, zr, &mut self.drones);
        }

        // 2. Мягкое выталкивание пересекающихся баз по дискам Ядра (`40`) и Узлов (`50`).
        let mut all_disks: Vec<BaseDisk> = Vec::new();
        for (&id, base) in &self.bases {
            all_disks.extend(movement::collect_base_disks(
                id,
                base.x,
                base.y,
                &base.grid,
                balance,
            ));
        }
        let push_deltas = movement::compute_base_push_deltas(&all_disks, dt_sec, balance);
        for (id, dx, dy) in push_deltas {
            if let Some(base) = self.bases.get_mut(&id) {
                let old_x = base.x;
                let old_y = base.y;
                let zr = movement::zone_radius(base.grid.hq_level(), balance);
                base.x += dx;
                base.y += dy;
                movement::carry_patrol_drones(id, old_x, old_y, dx, dy, zr, &mut self.drones);
            }
        }
    }
}
