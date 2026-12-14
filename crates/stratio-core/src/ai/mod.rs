//! Модуль ИИ: директор заполнения комнаты, системные Ульи и PvP-боты.
//! Опирается на docs/architecture.md §9: `AiState` хранится отдельно от `WorldState`,
//! а все изменения жизненного цикла комнаты идут строго через `RoomAction`.

mod director;
pub mod hive;
mod pvp_bot;

use crate::config::BalanceConfig;
use crate::world::{GameCommand, RoomAction, WorldState};

/// Дефолтный сид ИИ для `AiState::new` (обратная совместимость без явного сида).
const DEFAULT_AI_SEED: u64 = 1;

/// Внешняя память ИИ и директора комнаты (живёт рядом с `WorldState` в `stratio-game`).
pub struct AiState {
    director: director::DirectorState,
    hive: hive::HiveState,
    pvp: pvp_bot::PvpBotState,
}

impl AiState {
    /// Создаёт начальное состояние ИИ и директора с дефолтным сидом (`DEFAULT_AI_SEED`).
    pub fn new(balance: &BalanceConfig) -> Self {
        Self::with_seed(balance, DEFAULT_AI_SEED)
    }

    /// Создаёт начальное состояние ИИ и директора с заданным детерминированным сидом матча.
    pub fn with_seed(balance: &BalanceConfig, match_seed: u64) -> Self {
        Self {
            director: director::DirectorState::new(balance),
            hive: hive::HiveState::with_seed(match_seed),
            pvp: pvp_bot::PvpBotState::with_seed(match_seed),
        }
    }

    /// Возвращает индекс архетипа PvP-бота `player_id` в `balance.ai.archetypes` (для отчётов/логов).
    pub fn bot_archetype_index(&self, player_id: u32) -> Option<usize> {
        self.pvp.archetype_index(player_id)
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
