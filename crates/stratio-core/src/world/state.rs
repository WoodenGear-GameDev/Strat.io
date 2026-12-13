//! Состояние одной игровой комнаты (`WorldState`) и баз всех подключённых игроков.
//! Опирается на docs/architecture.md §5 и §7.

use std::collections::HashMap;

use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::drone::{self, BaseSteeringInfo, Drone, DroneRole, SquadTarget};
use crate::economy::EconomyState;
use crate::grid;

use super::spawn::{self, SpawnPoint};

/// Количество цветов палитры игроков (циклически назначаются по `player_id`).
const PLAYER_COLOR_COUNT: u8 = 8;

/// Полное состояние одной базы игрока в комнате.
pub struct PlayerBase {
    pub id: u32,
    pub nickname: String,
    pub color_id: u8,
    /// Мировая позиция центра Ядра `(0, 0)` этой базы на арене.
    pub x: f32,
    pub y: f32,
    pub grid: BaseGrid,
    pub economy: EconomyState,
    /// Последний обработанный сервером номер команды `seq` этого игрока.
    pub last_ack_seq: u32,
    /// Тумблер «Автоподкрепление»: новые дроны из Казарм сразу летят к `squad_target`.
    pub auto_reinforce: bool,
    /// Единственная цель отряда игрока (`None` — дроны дома, `Point` — летят в точку).
    pub squad_target: SquadTarget,
}

/// Авторитетное состояние одной игровой комнаты (`room_id = 0` на старте).
pub struct WorldState {
    tick: u32,
    next_player_id: u32,
    next_drone_id: u32,
    spawn_anchors: Vec<SpawnPoint>,
    bases: HashMap<u32, PlayerBase>,
    drones: Vec<Drone>,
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
        }
    }

    /// Текущий номер тика комнаты (`20` Гц).
    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// Возвращает таблицу всех живых баз комнаты.
    pub fn bases(&self) -> &HashMap<u32, PlayerBase> {
        &self.bases
    }

    /// Возвращает список всех живых дронов комнаты.
    pub fn drones(&self) -> &[Drone] {
        &self.drones
    }

    /// Возвращает изменяемую ссылку на базу игрока `player_id`.
    pub fn base_mut(&mut self, player_id: u32) -> Option<&mut PlayerBase> {
        self.bases.get_mut(&player_id)
    }

    /// Добавляет нового игрока в комнату, спавнит его по спирали подсолнуха и возвращает `player_id`.
    /// Возвращает `None`, если комната заполнена (`max_players`).
    pub fn add_player(&mut self, nickname: String, balance: &BalanceConfig) -> Option<u32> {
        if self.bases.len() >= balance.world.max_players {
            return None;
        }

        let existing_centers: Vec<(f32, f32)> = self
            .bases
            .values()
            .map(|base| (base.x, base.y))
            .collect();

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
            },
        );
        Some(player_id)
    }

    /// Удаляет базу и всех дронов игрока с арены (вызывается сразу при закрытии WS в MVP).
    pub fn remove_player(&mut self, player_id: u32) {
        self.bases.remove(&player_id);
        self.drones.retain(|drone| drone.owner_id != player_id);
    }

    /// Задаёт точку цели отряда игрока и переводит всех его дронов в активный отряд (`Squad`).
    /// Если точка попала внутрь `R_dock` его базы — выполняет отзыв домой (`recall_squad_home`).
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

    /// Переключает тумблер `Автоподкрепление` у игрока.
    pub fn set_auto_reinforce(&mut self, player_id: u32, enabled: bool) {
        if let Some(base) = self.bases.get_mut(&player_id) {
            base.auto_reinforce = enabled;
        }
    }

    /// Сбрасывает `squad_target` игрока в `None` и возвращает всех его дронов в гарнизон.
    /// Тумблер `auto_reinforce` при этом НЕ выключается (docs/client_and_controls.md §3).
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

    /// Продвигает мир на один фиксированный тик (`dt_sec = 0.05` с на `20` Гц):
    /// начисляет Энергию, двигает ремонты, руины, спавн Казарм и полярное руление дронов.
    pub fn step_tick(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        self.tick = self.tick.wrapping_add(1);

        let mut steering_bases: Vec<BaseSteeringInfo> = Vec::with_capacity(self.bases.len());
        for base in self.bases.values_mut() {
            base.economy.step_income(&base.grid, balance, dt_sec);
            crate::building::step_repairs(&mut base.grid, dt_sec);
            crate::building::step_ruins(&mut base.grid, dt_sec);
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
            let welzl_r = grid::open_hexes_enclosing_circle(
                base.grid.open_hexes(),
                balance.world.hex_size,
            )
            .radius;
            steering_bases.push(BaseSteeringInfo {
                owner_id: base.id,
                x: base.x,
                y: base.y,
                welzl_r,
                hq_level: base.grid.hq_level(),
                squad_target: base.squad_target,
            });
        }

        drone::step_drones(&mut self.drones, &steering_bases, dt_sec, balance);

        // Если у игрока с выключенным `auto_reinforce` не осталось живых дронов в отряде —
        // сбрасываем внешнюю цель в `None` (docs/client_and_controls.md §4).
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
}
