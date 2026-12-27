//! Общая сетенезависимая игровая комната Stratio (`stratio-room`).
//! Объединяет `stratio-core` (`WorldState`, `AiState`, тик `20` Гц) и `stratio-protocol`
//! (`ClientMsg`, `ServerMsg`, туман войны `visibility`), без `tokio`, `axum` и `wasm-bindgen`.
//! Переиспользуется одновременно сервером `stratio-game` и локальным оффлайн-режимом в `stratio-wasm`.

pub mod visibility;

use serde::{Deserialize, Serialize};
use stratio_core::BalanceConfig;
use stratio_core::ai::{self, AiSnapshot, AiState};
use stratio_core::command::{self, GameCommand};
use stratio_core::tick;
use stratio_core::types::ActionError;
use stratio_core::world::WorldState;
use stratio_protocol::{ClientMsg, ErrorCode};

/// Шаг фиксированного тика комнаты (`20` Гц = `0.05` с).
pub const TICK_DT_SEC: f32 = 0.05;
/// Период рассылки `MatchLeaderboard` в тиках (`20` тиков = `1` Гц).
pub const LEADERBOARD_EVERY_TICKS: u32 = 20;
/// Версия бинарного формата сохранения локального мира (`RoomSave`).
const ROOM_SAVE_VERSION: u16 = 1;

/// Заимствующий вид `RoomSave` для сериализации без клонирования `WorldState`.
#[derive(Serialize)]
struct RoomSaveRef<'a> {
    version: u16,
    world: &'a WorldState,
    ai: AiSnapshot,
    local_player_id: Option<u32>,
}

/// Компактный бинарный снимок локальной комнаты для заморозки на диске (IndexedDB).
#[derive(Deserialize)]
struct RoomSave {
    version: u16,
    world: WorldState,
    ai: AiSnapshot,
    local_player_id: Option<u32>,
}

/// Единое состояние игровой комнаты (`WorldState` + `AiState` + `BalanceConfig`) без сетевого слоя.
pub struct RoomCore {
    pub world: WorldState,
    pub ai: AiState,
    pub balance: BalanceConfig,
}

impl RoomCore {
    /// Создаёт новую комнату с заданным детерминированным сидом `match_seed`.
    pub fn with_seed(balance: BalanceConfig, match_seed: u64) -> Self {
        let world = WorldState::with_seed(&balance, match_seed);
        let ai = AiState::with_seed(&balance, match_seed);
        Self { world, ai, balance }
    }

    /// Фаза 1 (ИИ): собирает и применяет команды PvP-ботов и системные действия директора.
    pub fn step_ai(&mut self, dt_sec: f32) {
        let (ai_cmds, room_actions) =
            ai::collect_ai_commands(&self.world, &mut self.ai, dt_sec, &self.balance);
        for action in room_actions {
            command::apply_room_action(&mut self.world, action, &self.balance);
        }
        for (participant_id, cmd) in ai_cmds {
            let _ = command::apply_command(&mut self.world, participant_id, cmd, &self.balance);
        }
    }

    /// Фазы 2–5: экономика, движение, бой, разрушения и деградация скрытых целей в тумане.
    pub fn step_world(&mut self, dt_sec: f32) {
        tick::step_tick(&mut self.world, dt_sec, &self.balance);
    }

    /// Транслирует и применяет один клиентский пакет `ClientMsg` для участника `player_id`.
    /// Возвращает `(seq, error_code)` для обновления `last_ack_seq` и отправки `ActionError`.
    pub fn apply_client_msg(&mut self, player_id: u32, msg: ClientMsg) -> (Option<u32>, Option<ErrorCode>) {
        let (seq_opt, cmd_opt) = decode_client_msg(msg);
        let err_code = match cmd_opt {
            Some(cmd) => command::apply_command(&mut self.world, player_id, cmd, &self.balance)
                .err()
                .map(action_error_to_code),
            None => None,
        };
        (seq_opt, err_code)
    }

    /// Сериализует текущее состояние мира и ИИ в компактный бинарный буфер `postcard`.
    pub fn encode_save(&self, local_player_id: Option<u32>) -> Result<Vec<u8>, postcard::Error> {
        let save = RoomSaveRef {
            version: ROOM_SAVE_VERSION,
            world: &self.world,
            ai: self.ai.to_snapshot(),
            local_player_id,
        };
        postcard::to_stdvec(&save)
    }

    /// Восстанавливает комнату и `local_player_id` из бинарного сохранения `postcard`.
    pub fn decode_save(bytes: &[u8], balance: BalanceConfig) -> Result<(Self, Option<u32>), &'static str> {
        let mut save: RoomSave = postcard::from_bytes(bytes).map_err(|_| "invalid save bytes")?;
        if save.version != ROOM_SAVE_VERSION {
            return Err("unsupported save version");
        }
        save.world.restore_transient(&balance);
        let ai = AiState::from_snapshot(save.ai, &balance);
        Ok((
            Self {
                world: save.world,
                ai,
                balance,
            },
            save.local_player_id,
        ))
    }
}

/// Переводит доменную ошибку ядра `ActionError` в сетевой код `ErrorCode`.
pub fn action_error_to_code(err: ActionError) -> ErrorCode {
    match err {
        ActionError::InvalidSlot => ErrorCode::InvalidSlot,
        ActionError::NotEnoughResources => ErrorCode::NotEnoughResources,
    }
}

/// Транслирует входящий сетевой пакет `ClientMsg` в пару `(seq, GameCommand)`.
pub fn decode_client_msg(msg: ClientMsg) -> (Option<u32>, Option<GameCommand>) {
    match msg {
        ClientMsg::Join { .. } | ClientMsg::Ping { .. } => (None, None),
        ClientMsg::Build { seq, slot, kind } => {
            (Some(seq), Some(GameCommand::Build { slot, kind }))
        }
        ClientMsg::Upgrade { seq, slot } => (Some(seq), Some(GameCommand::Upgrade { slot })),
        ClientMsg::Repair { seq, slot } => (Some(seq), Some(GameCommand::Repair { slot })),
        ClientMsg::Sell { seq, slot } => (Some(seq), Some(GameCommand::Sell { slot })),
        ClientMsg::SetBarracksMode {
            seq,
            slot,
            drone_kind,
        } => (
            Some(seq),
            Some(GameCommand::SetBarracksMode { slot, drone_kind }),
        ),
        ClientMsg::SetTurretMode { seq, slot, mode } => {
            (Some(seq), Some(GameCommand::SetTurretMode { slot, mode }))
        }
        ClientMsg::BaseTeleport { seq, x, y } => {
            (Some(seq), Some(GameCommand::BaseTeleport { x, y }))
        }
        ClientMsg::SetTeleportAim { seq, active } => {
            (Some(seq), Some(GameCommand::SetTeleportAim { active }))
        }
        ClientMsg::SquadOrder { seq, target } => (Some(seq), Some(GameCommand::SquadOrder(target))),
        ClientMsg::SquadSetAutoReinforce { seq, enabled } => (
            Some(seq),
            Some(GameCommand::SquadSetAutoReinforce { enabled }),
        ),
        ClientMsg::SquadRecallHome { seq } => (Some(seq), Some(GameCommand::SquadRecallHome)),
        ClientMsg::BaseOrder { seq, target } => (Some(seq), Some(GameCommand::BaseOrder(target))),
    }
}
