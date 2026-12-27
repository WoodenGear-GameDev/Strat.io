//! Модуль ИИ: директор заполнения комнаты и PvP-боты.
//! Опирается на docs/architecture.md §9: `AiState` хранится отдельно от `WorldState`,
//! читает мир строго в режиме read-only и возвращает только `(GameCommand, RoomAction)`.

mod director;
mod pvp_bot;

use serde::{Deserialize, Serialize};

use crate::command::GameCommand;
use crate::config::BalanceConfig;
use crate::world::{RoomAction, WorldState};

/// Компактный сериализуемый срез `AiState` (таймеры директора и архетипы живых ботов).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AiSnapshot {
    pub bot_respawn_timer_sec: f32,
    pub initial_fill_done: bool,
    pub next_bot_name_idx: usize,
    pub pvp_rng_seed: u64,
    pub bot_archetypes: Vec<(u32, usize)>,
}

/// Внешняя память ИИ и директора комнаты (живёт рядом с `WorldState` в `stratio-game`, `stratio-room` и `stratio-sim`).
pub struct AiState {
    director: director::DirectorState,
    pvp: pvp_bot::PvpBotState,
}

impl AiState {
    /// Создаёт начальное состояние ИИ и директора с заданным детерминированным сидом матча.
    pub fn with_seed(balance: &BalanceConfig, match_seed: u64) -> Self {
        Self {
            director: director::DirectorState::new(balance),
            pvp: pvp_bot::PvpBotState::with_seed(balance, match_seed),
        }
    }

    /// Возвращает индекс архетипа PvP-бота `player_id` в `balance.ai.archetypes` (для отчётов/логов).
    pub fn bot_archetype_index(&self, player_id: u32) -> Option<usize> {
        self.pvp.archetype_index(player_id)
    }

    /// Снимает компактный срез `AiState` для сохранения локального мира на диск.
    pub fn to_snapshot(&self) -> AiSnapshot {
        let (bot_respawn_timer_sec, initial_fill_done, next_bot_name_idx) = self.director.snapshot();
        let (pvp_rng_seed, bot_archetypes) = self.pvp.snapshot();
        AiSnapshot {
            bot_respawn_timer_sec,
            initial_fill_done,
            next_bot_name_idx,
            pvp_rng_seed,
            bot_archetypes,
        }
    }

    /// Восстанавливает `AiState` из сохранённого среза `AiSnapshot`.
    pub fn from_snapshot(snap: AiSnapshot, balance: &BalanceConfig) -> Self {
        Self {
            director: director::DirectorState::from_snapshot(
                snap.bot_respawn_timer_sec,
                snap.initial_fill_done,
                snap.next_bot_name_idx,
            ),
            pvp: pvp_bot::PvpBotState::from_snapshot(balance, snap.pvp_rng_seed, snap.bot_archetypes),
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
    pvp_bot::step(world, &mut ai.pvp, dt_sec, balance, &mut commands);
    (commands, actions)
}
