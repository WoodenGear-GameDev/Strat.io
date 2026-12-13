//! Состояние одной игровой комнаты (`WorldState`) и баз всех подключённых игроков.
//! Опирается на docs/architecture.md §5 и §7.

use std::collections::HashMap;

use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::economy::EconomyState;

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
}

/// Авторитетное состояние одной игровой комнаты (`room_id = 0` на старте).
pub struct WorldState {
    tick: u32,
    next_player_id: u32,
    spawn_anchors: Vec<SpawnPoint>,
    bases: HashMap<u32, PlayerBase>,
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
            spawn_anchors,
            bases: HashMap::new(),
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
            },
        );
        Some(player_id)
    }

    /// Удаляет базу игрока с арены (вызывается сразу при закрытии WS в MVP).
    pub fn remove_player(&mut self, player_id: u32) {
        self.bases.remove(&player_id);
    }

    /// Продвигает мир на один фиксированный тик (`dt_sec = 0.05` с на `20` Гц):
    /// начисляет пассивный доход Энергии, двигает плавные ремонты и таймеры руин.
    pub fn step_tick(&mut self, dt_sec: f32, balance: &BalanceConfig) {
        self.tick = self.tick.wrapping_add(1);
        for base in self.bases.values_mut() {
            base.economy.step_income(&base.grid, balance, dt_sec);
            crate::building::step_repairs(&mut base.grid, dt_sec);
            crate::building::step_ruins(&mut base.grid, dt_sec);
        }
    }
}
