//! Модуль ИИ: директор заполнения комнаты, системные Ульи и PvP-боты.
//! Опирается на docs/architecture.md §9: `AiState` хранится отдельно от `WorldState`,
//! а все изменения жизненного цикла комнаты идут строго через `RoomAction`.

mod director;
pub mod hive;
mod pvp_bot;

use crate::config::BalanceConfig;
use crate::world::{GameCommand, RoomAction, WorldState};

/// Внешняя память ИИ и директора комнаты (живёт рядом с `WorldState` в `stratio-game`).
pub struct AiState {
    director: director::DirectorState,
    hive: hive::HiveState,
    pvp: pvp_bot::PvpBotState,
}

impl AiState {
    /// Создаёт начальное состояние ИИ и директора по параметрам `balance/pve.toml` и `balance/ai.toml`.
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            director: director::DirectorState::new(balance),
            hive: hive::HiveState::new(),
            pvp: pvp_bot::PvpBotState::new(),
        }
    }
}

/// Фаза 1 тика: собирает игровые команды ИИ (`GameCommand`) и системные действия директора (`RoomAction`).
pub fn collect_ai_commands(
    world: &WorldState,
    ai: &mut AiState,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> (Vec<(u32, GameCommand)>, Vec<RoomAction>) {
    let mut commands = Vec::new();
    let mut actions = Vec::new();
    director::step(world, &mut ai.director, dt_sec, balance, &mut actions);
    hive::step(world, &mut ai.hive, dt_sec, balance, &mut commands);
    pvp_bot::step(world, &mut ai.pvp, dt_sec, balance, &mut commands);
    (commands, actions)
}
