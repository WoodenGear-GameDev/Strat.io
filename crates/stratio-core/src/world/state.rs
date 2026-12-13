//! Состояние одной игровой комнаты (`WorldState`) и баз всех подключённых игроков.
//! Опирается на docs/architecture.md §5–§8: 6-фазный цикл тика `20` Гц.

use std::collections::HashMap;

use crate::attractor::{self, Attractor};
use crate::building::{self, BaseGrid, SlotId};
use crate::combat::{self, GameOverEvent, HitscanShotEvent, MeleeHitEvent, RedFogSpot};
use crate::config::BalanceConfig;
use crate::drone::{self, Drone, DroneRole, SquadTarget};
use crate::economy::EconomyState;
use crate::grid;
use crate::movement::{self, BaseDisk, TeleportCharge};

use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;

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
    pub squad_target: SquadTarget,
    /// Таймер спавн-щита (`40` с при старте).
    pub spawn_shield_sec: f32,
    /// Таймер щита апа Ядра (`15` с).
    pub upgrade_shield_sec: f32,
    /// Пока `true`, поле давления колец отключено для дронов владельца (снимается при выходе в кольцо).
    pub hq_upgrade_shield: bool,
    /// Точка назначения для движения базы на Движках (`BaseMove`).
    pub move_target: Option<(f32, f32)>,
    /// Активная зарядка Гиперпрыжка (`1.05` с).
    pub teleport: Option<TeleportCharge>,
    /// Ручной фокус турелей и гарнизона на вражеском модуле (`SetFocus`).
    pub manual_focus: Option<(u32, SlotId)>,
    /// Общая точка пролома (`Shared Breach Target`) для турелей.
    pub shared_breach_target: Option<(u32, SlotId)>,
    /// Сколько секунд прошло с последней атаки врага по зданию этой базы.
    pub last_attacked_sec: f32,
    pub score: f32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub survival_sec: f32,
}

impl PlayerBase {
    /// Возвращает `true`, если на базе активен спавн-щит или щит апа Ядра.
    pub fn has_shield(&self) -> bool {
        self.spawn_shield_sec > 0.0 || self.upgrade_shield_sec > 0.0
    }

    /// Немедленно сбрасывает оба щита (вызывается при старте зарядки Гиперпрыжка).
    pub fn clear_shields(&mut self) {
        self.spawn_shield_sec = 0.0;
        self.upgrade_shield_sec = 0.0;
        self.hq_upgrade_shield = false;
    }

    /// Включает `15`-секундный щит апа Ядра и временно отключает давление колец для своих дронов.
    pub fn on_hq_upgraded(&mut self, balance: &BalanceConfig) {
        self.upgrade_shield_sec = self.upgrade_shield_sec.max(balance.world.hq_upgrade_shield_sec);
        self.hq_upgrade_shield = true;
    }
}

/// Системное действие жизненного цикла комнаты, недоступное обычным игрокам (`docs/architecture.md` §9).
/// Новые варианты (`SpawnBot`, `DespawnBot`, `SpawnHive`) добавляются Just-In-Time на Этапе C.3.
pub enum RoomAction {
    /// Спавнит новый разрушаемый Аттрактор в кольце `ring` (`0..=2`) в точке `(x, y)`.
    SpawnAttractor { ring: u8, x: f32, y: f32 },
}

/// Авторитетное состояние одной игровой комнаты (`room_id = 0` на старте).
pub struct WorldState {
    tick: u32,
    next_player_id: u32,
    next_drone_id: u32,
    next_attractor_id: u32,
    spawn_anchors: Vec<SpawnPoint>,
    bases: HashMap<u32, PlayerBase>,
    drones: Vec<Drone>,
    attractors: Vec<Attractor>,
    attractor_spawn_timer_sec: f32,
    red_fog: Vec<RedFogSpot>,
    last_hitscan_shots: Vec<HitscanShotEvent>,
    last_melee_hits: Vec<MeleeHitEvent>,
    last_game_overs: Vec<GameOverEvent>,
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
            next_attractor_id: 1,
            spawn_anchors,
            bases: HashMap::new(),
            drones: Vec::new(),
            attractors: Vec::new(),
            attractor_spawn_timer_sec: balance.pve.attractor.initial_delay_sec,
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

    pub fn attractors(&self) -> &[Attractor] {
        &self.attractors
    }

    /// Исполняет системное действие жизненного цикла комнаты (`RoomAction`).
    pub fn apply_room_action(&mut self, action: RoomAction, balance: &BalanceConfig) {
        match action {
            RoomAction::SpawnAttractor { ring, x, y } => {
                if self.attractors.len() >= balance.pve.attractor.max_active {
                    return;
                }
                let id = self.next_attractor_id;
                self.next_attractor_id += 1;
                self.attractors.push(Attractor::new(id, ring, x, y, balance));
            }
        }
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

        let mut existing_centers: Vec<(f32, f32)> =
            self.bases.values().map(|b| (b.x, b.y)).collect();
        existing_centers.extend(self.attractors.iter().map(|a| (a.x, a.y)));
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
                squad_target: SquadTarget::None,
                spawn_shield_sec: balance.world.spawn_protection_sec,
                upgrade_shield_sec: 0.0,
                hq_upgrade_shield: false,
                move_target: None,
                teleport: None,
                manual_focus: None,
                shared_breach_target: None,
                last_attacked_sec: 999.0,
                score: 0.0,
                kills: 0,
                buildings_destroyed: 0,
                survival_sec: 0.0,
            },
        );
        Some(player_id)
    }

    /// Удаляет базу и всех дронов игрока с арены (вызывается сразу при закрытии WS в MVP).
    pub fn remove_player(&mut self, player_id: u32) {
        self.bases.remove(&player_id);
        self.drones.retain(|d| d.owner_id != player_id);
    }

    /// Задаёт точку цели отряда игрока и переводит всех его дронов в активный отряд (`Squad`).
    pub fn order_squad_point(
        &mut self,
        player_id: u32,
        x: f32,
        y: f32,
        balance: &BalanceConfig,
    ) {
        let Some(base) = self.bases.get_mut(&player_id) else {
            return;
        };
        let welzl_r =
            grid::open_hexes_enclosing_circle(base.grid.open_hexes(), balance.world.hex_size)
                .radius;
        let r_dock = drone::dock_radius(welzl_r, balance);
        if (x - base.x).hypot(y - base.y) <= r_dock {
            self.recall_squad_home(player_id);
            return;
        }

        base.squad_target = SquadTarget::Point { x, y };
        for d in &mut self.drones {
            if d.owner_id == player_id {
                d.role = DroneRole::Squad;
                d.en_route_manual = true;
            }
        }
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
        let Some(base) = self.bases.get_mut(&player_id) else {
            return;
        };
        base.squad_target = SquadTarget::Entity {
            target_player_id,
            slot,
            last_x: tx,
            last_y: ty,
        };
        for d in &mut self.drones {
            if d.owner_id == player_id {
                d.role = DroneRole::Squad;
                d.en_route_manual = true;
            }
        }
    }

    pub fn set_auto_reinforce(&mut self, player_id: u32, enabled: bool) {
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.auto_reinforce = enabled;
        }
    }

    pub fn recall_squad_home(&mut self, player_id: u32) {
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.squad_target = SquadTarget::None;
        }
        for d in &mut self.drones {
            if d.owner_id == player_id {
                d.role = DroneRole::Garrison;
                d.en_route_manual = false;
            }
        }
    }

    /// Задаёт точку движения базы на Движках (`BaseMove`).
    pub fn set_base_move(&mut self, player_id: u32, x: f32, y: f32) {
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.move_target = Some((x, y));
        }
    }

    /// Задаёт ручной фокус огня турелям и гарнизону (`SetFocus`).
    pub fn set_manual_focus(
        &mut self,
        player_id: u32,
        target_player_id: u32,
        slot: SlotId,
    ) {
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
            base.manual_focus = Some((target_player_id, slot));
            base.shared_breach_target = Some((target_player_id, slot));
        }
    }

    /// Пытается запустить зарядку Гиперпрыжка (`1.05` с): проверяет обзор, клиренсы и Энергию,
    /// списывает цену и мгновенно сбрасывает оба щита базы.
    pub fn start_teleport(
        &mut self,
        player_id: u32,
        to_x: f32,
        to_y: f32,
        balance: &BalanceConfig,
    ) -> Result<(), bool> {
        // Возвращает `Err(true)` при нехватке Энергии, `Err(false)` при невалидной точке.
        let Some(base) = self.bases.get(&player_id) else {
            return Err(false);
        };
        if base.teleport.is_some() {
            return Err(false);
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
            return Err(false);
        }

        let cost = movement::teleport_cost(&base.grid, base.x, base.y, to_x, to_y, balance);
        let Some(base_mut) = self.bases.get_mut(&player_id) else {
            return Err(false);
        };
        if base_mut.economy.energy < cost {
            return Err(true);
        }

        base_mut.economy.energy -= cost;
        base_mut.clear_shields();
        base_mut.move_target = None;
        base_mut.teleport = Some(TeleportCharge {
            target_x: to_x,
            target_y: to_y,
            remaining_sec: balance.world.teleport_charge_sec,
        });
        Ok(())
    }

    /// Продвигает мир на один фиксированный тик (`dt_sec = 0.05` с на `20` Гц).
    pub fn step_tick(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        self.tick = self.tick.wrapping_add(1);
        self.last_hitscan_shots.clear();
        self.last_melee_hits.clear();

        // Фаза 2: таймеры, экономика, ремонты, руины, спавн Казарм и Аттракторы.
        self.step_attractors(dt_sec, balance);
        for base in self.bases.values_mut() {
            base.survival_sec += dt_sec;
            base.spawn_shield_sec = (base.spawn_shield_sec - dt_sec).max(0.0);
            base.upgrade_shield_sec = (base.upgrade_shield_sec - dt_sec).max(0.0);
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
                base.squad_target,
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
            .filter(|b| b.has_shield())
            .map(|b| (b.id, b.x, b.y, movement::zone_radius(b.grid.hq_level(), balance)))
            .collect();
        movement::push_drones_out_of_shields(&mut self.drones, &shielded, balance);

        // Фаза 4: бой (`hitscan` + контактный `melee` + PvE-бой против активных Аттракторов).
        let (mut shots, mut hits) =
            combat::step_hitscan(&mut self.bases, &mut self.drones, dt_sec, balance);
        let (mut melee_events, melee_hits) =
            combat::step_melee(&mut self.bases, &mut self.drones, dt_sec, balance);
        hits.extend(melee_hits);
        attractor::step_attractor_combat(
            &mut self.bases,
            &mut self.drones,
            &mut self.attractors,
            &mut shots,
            &mut melee_events,
            balance,
        );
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
            if !base.auto_reinforce && !matches!(base.squad_target, SquadTarget::None) {
                let has_squad = self
                    .drones
                    .iter()
                    .any(|d| d.owner_id == base.id && d.role == DroneRole::Squad);
                if !has_squad {
                    base.squad_target = SquadTarget::None;
                }
            }
        }
    }

    fn step_base_movements(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        let hex_size = balance.world.hex_size;
        let ids: Vec<u32> = self.bases.keys().copied().collect();

        // 1. Зарядка Гиперпрыжка, Движки (включая авто-подлёт при фокусе) и гравитация колец.
        for id in ids {
            let focus_pos = self.bases.get(&id).and_then(|b| {
                let (tid, slot) = b.manual_focus?;
                let tb = self.bases.get(&tid)?;
                tb.grid
                    .has_building(slot)
                    .then(|| combat::building_world_pos(tb, slot, hex_size))
            });

            let Some(base) = self.bases.get_mut(&id) else {
                continue;
            };
            let old_x = base.x;
            let old_y = base.y;
            let zr = movement::zone_radius(base.grid.hq_level(), balance);

            // Если идёт зарядка Гиперпрыжка — стягиваем патруль (`320` px/s) и завершаем прыжок.
            if let Some(mut tp) = base.teleport {
                movement::pull_patrol_for_teleport(id, base.x, base.y, &mut self.drones, dt_sec, balance);
                tp.remaining_sec -= dt_sec;
                if tp.remaining_sec <= 0.0 {
                    let dx = tp.target_x - base.x;
                    let dy = tp.target_y - base.y;
                    base.x = tp.target_x;
                    base.y = tp.target_y;
                    base.teleport = None;
                    movement::carry_patrol_drones(id, old_x, old_y, dx, dy, zr, &mut self.drones);
                } else {
                    base.teleport = Some(tp);
                }
                continue;
            }

            let speed = movement::base_move_speed(&base.grid, balance);
            if speed > 0.0 {
                if let Some((tx, ty)) = base.move_target {
                    let (_, reached) =
                        movement::step_base_move(&mut base.x, &mut base.y, tx, ty, 0.0, speed, dt_sec);
                    if reached {
                        base.move_target = None;
                    }
                } else if let Some((fx, fy)) = focus_pos {
                    let max_t_range = movement::max_turret_range(&base.grid, balance);
                    let stop_dist = (zr + max_t_range * 0.85 - 28.0).max(zr + 50.0);
                    movement::step_base_move(
                        &mut base.x,
                        &mut base.y,
                        fx,
                        fy,
                        stop_dist,
                        speed,
                        dt_sec,
                    );
                }
            }

            let hq_level = base.grid.hq_level();
            movement::step_mass_gravity(
                &mut base.x,
                &mut base.y,
                hq_level,
                &mut base.hq_upgrade_shield,
                dt_sec,
                balance,
            );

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

    /// Тикает телеграфы существующих Аттракторов и запускает спавн нового, когда слот свободен.
    fn step_attractors(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        for attr in &mut self.attractors {
            attr.step_telegraph(dt_sec);
        }

        if self.attractors.len() >= balance.pve.attractor.max_active {
            return;
        }

        self.attractor_spawn_timer_sec -= dt_sec;
        if self.attractor_spawn_timer_sec > 0.0 {
            return;
        }

        // Подсчитываем число живых баз в каждом из 3 колец и наличие в них Аттрактора.
        let mut players_in_ring = [0usize; 3];
        let mut occupied: Vec<(f32, f32)> = Vec::with_capacity(self.bases.len() + self.attractors.len());
        for base in self.bases.values() {
            let r = base.x.hypot(base.y);
            let ring_idx = if r <= balance.world.ring1_radius {
                0
            } else if r <= balance.world.ring2_radius {
                1
            } else {
                2
            };
            players_in_ring[ring_idx] += 1;
            occupied.push((base.x, base.y));
        }

        let mut has_attractor = [false; 3];
        for attr in &self.attractors {
            has_attractor[(attr.ring.min(2)) as usize] = true;
            occupied.push((attr.x, attr.y));
        }

        let seed = (self.tick as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (self.next_attractor_id as u64);
        let ring = attractor::pick_spawn_ring(players_in_ring, has_attractor, seed);
        let (x, y) = attractor::pick_spawn_position(ring, &occupied, balance, seed ^ 0xA5A5_5A5A);

        self.apply_room_action(RoomAction::SpawnAttractor { ring, x, y }, balance);
        self.attractor_spawn_timer_sec = balance.pve.attractor.spawn_interval_sec;
    }
}
