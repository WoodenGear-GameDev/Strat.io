//! Состояние одной игровой комнаты (`WorldState`) и конечные автоматы `PlayerBase`.
//! Опирается на docs/architecture.md §5–§8: 6-фазный цикл тика `20` Гц.

use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::attractor::{self, Attractor};
use crate::building::{self, ActionError, BaseGrid, BuildingKind, SlotId};
use crate::combat::{self, GameOverEvent, HitscanShotEvent, MeleeHitEvent, RedFogSpot, TargetSlot};
use crate::config::BalanceConfig;
use crate::drone::{self, Drone, DroneKind, DroneState, SquadOrder, SquadTarget};
use crate::economy::EconomyState;
use crate::grid::{self, ALL_RHOMBUSES, AxialCoord};
use crate::movement::{self, BaseDisk};

use super::command::{self, GameCommand};
use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;

/// Тип участника в комнате: живой игрок, PvP-бот или системная база Улья.
/// Определяет особые правила физики/экономики (например, Улей не выталкивается гравитацией из Кольца 1).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    Human,
    Bot,
    Hive,
}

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
    pub kind: ParticipantKind,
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
    /// Накопленный урон по Ядру базы от каждого атакующего (используется для дележа `75% / 25%` за Ядро Улья).
    pub hq_damage_by_player: HashMap<u32, f32>,
    pub score: f32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub survival_sec: f32,
}

impl PlayerBase {
    /// Возвращает `true`, если база принадлежит живому игроку.
    pub fn is_human(&self) -> bool {
        self.kind == ParticipantKind::Human
    }

    /// Возвращает `true`, если база управляется PvP-ботом.
    pub fn is_bot(&self) -> bool {
        self.kind == ParticipantKind::Bot
    }

    /// Возвращает `true`, если это системная PvE-база Улья.
    pub fn is_hive(&self) -> bool {
        self.kind == ParticipantKind::Hive
    }

    /// Возвращает `true`, если на базе активен любой защитный щит.
    pub fn has_shield(&self) -> bool {
        self.shield.is_active()
    }

    /// Включает `15`-секундный щит апа Ядра (`BaseShield::HqUpgrade`).
    pub fn on_hq_upgraded(&mut self, balance: &BalanceConfig) {
        self.shield = BaseShield::HqUpgrade {
            remaining_sec: balance.world.hq_upgrade_shield_sec,
        };
    }
}

/// Системное действие жизненного цикла комнаты, недоступное обычным игрокам (`docs/architecture.md` §9).
pub enum RoomAction {
    /// Спавнит новый разрушаемый Аттрактор в кольце `ring` (`0..=2`) в точке `(x, y)`.
    SpawnAttractor { ring: u8, x: f32, y: f32 },
    /// Спавнит нового PvP-бота в Кольце 1 со стандартным спавн-щитом `40` с.
    SpawnBot { nickname: String },
    /// Плавно выводит PvP-бота из комнаты (игнорирует людей и Ульи для безопасности).
    DespawnBot { player_id: u32 },
    /// Спавнит системную базу Улья для слота `slot_index` (`0..hive.count`) в Кольце 1.
    SpawnHive { slot_index: u8 },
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
                if self.attractors.len() >= balance.pve.attractor.max_active {
                    return;
                }
                let id = self.next_attractor_id;
                self.next_attractor_id += 1;
                self.attractors.push(Attractor::new(id, ring, x, y, balance));
            }
            RoomAction::SpawnBot { nickname } => {
                self.spawn_base(nickname, ParticipantKind::Bot, balance);
            }
            RoomAction::DespawnBot { player_id } => {
                // Защита: директор может выводить только PvP-ботов, но не людей и не Ульи.
                if self.bases.get(&player_id).is_some_and(|b| b.is_bot()) {
                    self.remove_player(player_id);
                }
            }
            RoomAction::SpawnHive { slot_index } => {
                self.spawn_hive(slot_index, balance);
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

    /// Добавляет нового живого игрока в комнату со спавн-щитом `40` с и возвращает `player_id`.
    pub fn add_player(&mut self, nickname: String, balance: &BalanceConfig) -> Option<u32> {
        self.spawn_base(nickname, ParticipantKind::Human, balance)
    }

    /// Общий спавн базы (человека, PvP-бота или Улья) по спирали подсолнуха в Кольце 1.
    fn spawn_base(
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
                kind,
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
                hq_damage_by_player: HashMap::new(),
                score: 0.0,
                kills: 0,
                buildings_destroyed: 0,
                survival_sec: 0.0,
            },
        );
        Some(player_id)
    }

    /// Спавнит системную базу Улья в Кольце 1 равномерно по кругу, без спавн-щита,
    /// с Ядром `hive.hq_level`, бесплатной стартовой застройкой и энергией `hive.energy_cap * 0.5`.
    fn spawn_hive(&mut self, slot_index: u8, balance: &BalanceConfig) {
        let mut seed = (self.next_player_id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (self.tick as u64)
            ^ ((slot_index as u64) << 8);
        let (hx, hy) = self.pick_hive_spawn_pos(slot_index, balance, &mut seed);

        let nickname = format!("Улей #{}", slot_index + 1);
        let Some(hive_id) = self.spawn_base(nickname, ParticipantKind::Hive, balance) else {
            return;
        };
        let Some(base) = self.bases.get_mut(&hive_id) else {
            return;
        };

        base.x = hx;
        base.y = hy;
        // У системного Улья нет стартовой неуязвимости — его можно атаковать сразу после появления.
        base.shield = BaseShield::None;

        // Апаем Ядро до `hive.hq_level` и бесплатно застраиваем стартовый аванпост
        // через временную экономику, чтобы соблюсти все правила `BaseGrid` и общего ребра.
        let mut temp_economy = EconomyState {
            energy: 1_000_000.0,
            essence: 1_000_000.0,
        };
        let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
        while base.grid.hq_level() < balance.pve.hive.hq_level {
            if building::upgrade(&mut base.grid, &mut temp_economy, hq_slot, balance).is_err() {
                break;
            }
        }
        seed_hive_outpost(&mut base.grid, &mut temp_economy, balance, &mut seed);

        base.economy.energy = balance.pve.hive.energy_cap * 0.5;
        base.economy.essence = 0.0;
    }

    /// Выбирает точку спавна Улья в Кольце 1: середина наибольшего углового промежутка
    /// между уже живыми Ульями, затем из 8 кандидатов рядом — самый далёкий от всех баз и Аттракторов.
    fn pick_hive_spawn_pos(
        &self,
        slot_index: u8,
        balance: &BalanceConfig,
        seed: &mut u64,
    ) -> (f32, f32) {
        let mut hive_angles: Vec<f32> = self
            .bases
            .values()
            .filter(|b| b.is_hive())
            .map(|b| b.y.atan2(b.x).rem_euclid(TAU))
            .collect();
        hive_angles.sort_by(|a, b| a.total_cmp(b));

        let mid_angle = if hive_angles.is_empty() {
            let count = balance.pve.hive.count.max(1) as f32;
            (slot_index as f32) * (TAU / count) + next_unit_f32(seed) * 0.5
        } else if hive_angles.len() == 1 {
            (hive_angles[0] + TAU * 0.5).rem_euclid(TAU)
        } else {
            let mut best_gap = -1.0_f32;
            let mut best_mid = 0.0_f32;
            for i in 0..hive_angles.len() {
                let a = hive_angles[i];
                let b = if i + 1 < hive_angles.len() {
                    hive_angles[i + 1]
                } else {
                    hive_angles[0] + TAU
                };
                let gap = b - a;
                if gap > best_gap {
                    best_gap = gap;
                    best_mid = (a + gap * 0.5).rem_euclid(TAU);
                }
            }
            best_mid
        };

        let mut obstacles: Vec<(f32, f32)> = self.bases.values().map(|b| (b.x, b.y)).collect();
        obstacles.extend(self.attractors.iter().map(|a| (a.x, a.y)));

        let min_r = balance.world.spawn_min_radius;
        let max_r = balance.world.spawn_max_radius.max(min_r + 1.0);
        let mut best_pos = (min_r * mid_angle.cos(), min_r * mid_angle.sin());
        let mut best_min_dist = -1.0_f32;

        for _ in 0..8 {
            let angle = mid_angle + (next_unit_f32(seed) - 0.5) * 0.44;
            let radius = min_r + next_unit_f32(seed) * (max_r - min_r);
            let x = radius * angle.cos();
            let y = radius * angle.sin();
            let min_dist = obstacles
                .iter()
                .map(|&(ox, oy)| (x - ox).hypot(y - oy))
                .fold(f32::INFINITY, f32::min);
            if min_dist > best_min_dist {
                best_min_dist = min_dist;
                best_pos = (x, y);
            }
        }
        best_pos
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

        // Фаза 2: таймеры, щиты, экономика, ремонты, руины, спавн Казарм и Аттракторы.
        self.step_attractors(dt_sec, balance);
        for base in self.bases.values_mut() {
            base.survival_sec += dt_sec;
            base.shield.tick(dt_sec);
            base.last_attacked_sec = (base.last_attacked_sec + dt_sec).min(999.0);

            base.economy.step_income(&base.grid, balance, dt_sec);
            if base.is_hive() {
                // Потолок Энергии Улья жёстко ограничен `hive.energy_cap` (`900.0`), чтобы он не копил бесконечный запас.
                base.economy.energy = base.economy.energy.min(balance.pve.hive.energy_cap);
            }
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

            // Системный Улей имеет Ядро Lv2, но стоит в Кольце 1 — гравитация колец на него не действует.
            if !base.is_hive() {
                movement::step_mass_gravity(&mut base.x, &mut base.y, hq_level, dt_sec, balance);
            }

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

/// Бесплатно собирает стартовый аванпост Улья: `target_barracks` Казарм Lv2 (2 Рейдера + 1 Стрелок),
/// `target_generators` Генераторов Lv2 в случайных ромбах и `target_turrets` Турелей Lv1 на внешнем периметре.
fn seed_hive_outpost(
    grid: &mut BaseGrid,
    temp_economy: &mut EconomyState,
    balance: &BalanceConfig,
    seed: &mut u64,
) {
    let hive = &balance.pve.hive;

    // 1. Сначала ставим Казармы Lv2 в случайные свободные гексы (вторая на Стрелков, остальные на Рейдеров).
    for i in 0..hive.target_barracks {
        let Some(slot) = pick_random_full_slot(grid, BuildingKind::Barracks, seed) else {
            break;
        };
        if building::build(grid, temp_economy, slot, BuildingKind::Barracks, balance).is_ok() {
            let _ = building::upgrade(grid, temp_economy, slot, balance);
            let drone_kind = if i == 1 {
                DroneKind::Shooter
            } else {
                DroneKind::Raider
            };
            let _ = building::set_barracks_mode(grid, slot, false, drone_kind, balance);
        }
    }

    // 2. Ставим Генераторы Lv2 в случайные свободные ромбы (примыкающие к Ядру/Казармам).
    for _ in 0..hive.target_generators {
        let Some(slot) = pick_random_generator_slot(grid, seed) else {
            break;
        };
        if building::build(grid, temp_economy, slot, BuildingKind::Generator, balance).is_ok() {
            let _ = building::upgrade(grid, temp_economy, slot, balance);
        }
    }

    // 3. Турели Lv1 ставим последними: к этому моменту открыт внешний пояс,
    // поэтому они ложатся на внешний край базы и разносятся подальше друг от друга.
    for _ in 0..hive.target_turrets {
        let Some(slot) = pick_outer_turret_slot(grid, balance.world.hex_size) else {
            break;
        };
        let _ = building::build(grid, temp_economy, slot, BuildingKind::Turret, balance);
    }
}

/// Выбирает случайный валидный целый гекс (`can_place`) для постройки модуля `kind`.
fn pick_random_full_slot(grid: &BaseGrid, kind: BuildingKind, seed: &mut u64) -> Option<SlotId> {
    let mut candidates: Vec<SlotId> = grid
        .open_hexes()
        .iter()
        .map(|&c| SlotId::Full(c))
        .filter(|&slot| building::can_place(grid, slot, kind))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|s| (s.coord().q, s.coord().r));
    let idx = (next_u64(seed) as usize) % candidates.len();
    Some(candidates[idx])
}

/// Выбирает случайный валидный ромб (`can_place`) для постройки Генератора.
fn pick_random_generator_slot(grid: &BaseGrid, seed: &mut u64) -> Option<SlotId> {
    let mut candidates: Vec<SlotId> = Vec::new();
    for &coord in grid.open_hexes() {
        for rh in ALL_RHOMBUSES {
            let slot = SlotId::Rhombus(coord, rh);
            if building::can_place(grid, slot, BuildingKind::Generator) {
                candidates.push(slot);
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|s| match *s {
        SlotId::Rhombus(c, r) => (c.q, c.r, r as u8),
        SlotId::Full(c) => (c.q, c.r, 255),
    });
    let idx = (next_u64(seed) as usize) % candidates.len();
    Some(candidates[idx])
}

/// Выбирает валидный гекс для Турели Улья на внешнем краю базы,
/// одновременно максимально удалённый от Ядра и разнесённый подальше от уже стоящих Турелей.
fn pick_outer_turret_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let existing_turrets: Vec<(f32, f32)> = grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == BuildingKind::Turret)
        .map(|(&slot, _)| grid::axial_to_pixel(slot.coord(), hex_size))
        .collect();

    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::NEG_INFINITY;

    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, BuildingKind::Turret) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let dist_hq = x.hypot(y);
        let min_turret_dist = if existing_turrets.is_empty() {
            0.0
        } else {
            existing_turrets
                .iter()
                .map(|&(tx, ty)| (x - tx).hypot(y - ty))
                .fold(f32::INFINITY, f32::min)
        };
        let score = dist_hq + min_turret_dist;
        if score > best_score {
            best_score = score;
            best_slot = Some(slot);
        }
    }
    best_slot
}

/// Детерминированный шаг `splitmix64` (без зависимости от системного времени ОС).
fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Возвращает псевдослучайное число в диапазоне `[0.0, 1.0)`.
fn next_unit_f32(state: &mut u64) -> f32 {
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}
