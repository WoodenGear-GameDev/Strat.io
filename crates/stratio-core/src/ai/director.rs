//! Директор заполнения комнаты: поддерживает целевое число участников (`humans + bots`)
//! (`docs/architecture.md` §9).

use crate::config::BalanceConfig;
use crate::world::{RoomAction, WorldState};

/// Короткие имена PvP-ботов (назначаются циклически при спавне).
const BOT_NAMES: &[&str] = &[
    "Vex", "Kira", "Nox", "Rift", "Taro", "Zed", "Mako", "Valk", "Echo", "Sable", "Flux", "Onyx",
    "Pyre", "Drift", "Kestrel", "Nova",
];

/// Память директора комнаты (живёт внутри `AiState`, вне `WorldState`).
pub struct DirectorState {
    bot_respawn_timer_sec: f32,
    /// `false` только до первого тика: позволяет заполнить арену сразу, не ожидая `15 × 4` с.
    initial_fill_done: bool,
    next_bot_name_idx: usize,
}

impl DirectorState {
    /// Инициализирует таймеры спавна PvP-ботов.
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            bot_respawn_timer_sec: balance.ai.director.bot_respawn_sec,
            initial_fill_done: false,
            next_bot_name_idx: 0,
        }
    }

    /// Возвращает минимальный срез таймеров директора для сохранения локального мира.
    pub(super) fn snapshot(&self) -> (f32, bool, usize) {
        (
            self.bot_respawn_timer_sec,
            self.initial_fill_done,
            self.next_bot_name_idx,
        )
    }

    /// Восстанавливает директора из сохранённого среза локального мира.
    pub(super) fn from_snapshot(
        bot_respawn_timer_sec: f32,
        initial_fill_done: bool,
        next_bot_name_idx: usize,
    ) -> Self {
        Self {
            bot_respawn_timer_sec,
            initial_fill_done,
            next_bot_name_idx,
        }
    }
}

/// Выполняет один шаг директора: поддерживает баланс живых игроков с PvP-ботами.
pub fn step(
    world: &WorldState,
    state: &mut DirectorState,
    dt_sec: f32,
    balance: &BalanceConfig,
    actions: &mut Vec<RoomAction>,
) {
    step_bots(world, state, dt_sec, balance, actions);
}

/// Поддерживает целевое число участников (`humans + bots == target_participants`)
/// и плавно выводит лишних ботов вне боя при заходе живых игроков.
fn step_bots(
    world: &WorldState,
    state: &mut DirectorState,
    dt_sec: f32,
    balance: &BalanceConfig,
    actions: &mut Vec<RoomAction>,
) {
    let dir = &balance.ai.director;
    let humans = world.bases.values().filter(|b| b.is_human()).count();
    let bots = world.bases.values().filter(|b| b.is_bot()).count();
    let total = humans + bots;

    // Стартовое заполнение комнаты на первом тике, чтобы арена сразу была живой.
    if !state.initial_fill_done {
        state.initial_fill_done = true;
        let missing = dir.target_participants.saturating_sub(total);
        for _ in 0..missing {
            actions.push(RoomAction::SpawnBot {
                nickname: next_bot_name(state),
            });
        }
        return;
    }

    if total < dir.target_participants {
        state.bot_respawn_timer_sec -= dt_sec;
        if state.bot_respawn_timer_sec <= 0.0 {
            actions.push(RoomAction::SpawnBot {
                nickname: next_bot_name(state),
            });
            state.bot_respawn_timer_sec = dir.bot_respawn_sec;
        }
        return;
    }

    // Если онлайн выше целевого и в комнате есть боты — плавно выводим одного бота вне боя.
    state.bot_respawn_timer_sec = dir.bot_respawn_sec;
    if total > dir.target_participants && bots > 0 {
        // `f32::total_cmp` безопасно сравнивает float (обычный `Ord` для `f32` в Rust не реализован из-за `NaN`).
        let candidate = world
            .bases
            .values()
            .filter(|b| b.is_bot() && b.combat.last_attacked_sec >= dir.despawn_grace_sec)
            .max_by(|a, b| a.combat.last_attacked_sec.total_cmp(&b.combat.last_attacked_sec));

        if let Some(bot) = candidate {
            actions.push(RoomAction::DespawnBot { player_id: bot.id });
        }
    }
}

/// Выдаёт следующее имя PvP-бота из `BOT_NAMES` по кругу.
fn next_bot_name(state: &mut DirectorState) -> String {
    let name = BOT_NAMES[state.next_bot_name_idx % BOT_NAMES.len()];
    state.next_bot_name_idx += 1;
    name.to_string()
}
