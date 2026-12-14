//! Директор заполнения комнаты: поддерживает целевое число участников (`humans + bots`)
//! и 3 слота системного Улья с таймерами возрождения (`docs/architecture.md` §9).

use crate::config::BalanceConfig;
use crate::world::{RoomAction, WorldState};

/// Короткие имена PvP-ботов (назначаются циклически при спавне).
const BOT_NAMES: &[&str] = &[
    "Vex", "Kira", "Nox", "Rift", "Taro", "Zed", "Mako", "Valk", "Echo", "Sable", "Flux", "Onyx",
    "Pyre", "Drift", "Kestrel", "Nova",
];

/// Короткая пауза после запроса спавна Улья, чтобы не отправить дубль до привязки ID на следующем тике.
const HIVE_SPAWN_RETRY_SEC: f32 = 1.0;

/// Состояние одного из `hive.count` (`3`) слотов Улья в Кольце 1.
struct HiveSlot {
    /// ID живой базы Улья в `WorldState`, либо `None`, если слот сейчас пуст.
    base_id: Option<u32>,
    /// Обратный отсчёт до возрождения (`25.0` с после гибели; `0.0` на старте комнаты).
    respawn_timer_sec: f32,
}

/// Память директора комнаты (живёт внутри `AiState`, вне `WorldState`).
pub struct DirectorState {
    hive_slots: Vec<HiveSlot>,
    bot_respawn_timer_sec: f32,
    /// `false` только до первого тика: позволяет заполнить арену сразу, не ожидая `15 × 4` с.
    initial_fill_done: bool,
    next_bot_name_idx: usize,
}

impl DirectorState {
    /// Инициализирует `hive.count` пустых слотов Улья (готовых к немедленному спавну) и таймеры ботов.
    pub fn new(balance: &BalanceConfig) -> Self {
        let mut hive_slots = Vec::with_capacity(balance.pve.hive.count);
        for _ in 0..balance.pve.hive.count {
            hive_slots.push(HiveSlot {
                base_id: None,
                respawn_timer_sec: 0.0,
            });
        }
        Self {
            hive_slots,
            bot_respawn_timer_sec: balance.ai.director.bot_respawn_sec,
            initial_fill_done: false,
            next_bot_name_idx: 0,
        }
    }
}

/// Выполняет один шаг директора: проверяет 3 слота Улья и баланс живых игроков с PvP-ботами.
pub fn step(
    world: &WorldState,
    state: &mut DirectorState,
    dt_sec: f32,
    balance: &BalanceConfig,
    actions: &mut Vec<RoomAction>,
) {
    step_hives(world, state, dt_sec, balance, actions);
    step_bots(world, state, dt_sec, balance, actions);
}

/// Поддерживает `balance.pve.hive.count` (`3`) живых баз Улья с задержкой возрождения `respawn_sec`.
fn step_hives(
    world: &WorldState,
    state: &mut DirectorState,
    dt_sec: f32,
    balance: &BalanceConfig,
    actions: &mut Vec<RoomAction>,
) {
    // 1. Проверяем, какие привязанные Ульи погибли (исчезли из `world.bases`).
    for slot in &mut state.hive_slots {
        if let Some(id) = slot.base_id
            && !world.bases.contains_key(&id)
        {
            slot.base_id = None;
            slot.respawn_timer_sec = balance.pve.hive.respawn_sec;
        }
    }

    // 2. Привязываем свежезаспавненные базы Улья к свободным слотам.
    for (&base_id, base) in &world.bases {
        if !base.is_hive() {
            continue;
        }
        let already_bound = state
            .hive_slots
            .iter()
            .any(|slot| slot.base_id == Some(base_id));
        if already_bound {
            continue;
        }
        if let Some(free_slot) = state.hive_slots.iter_mut().find(|s| s.base_id.is_none()) {
            free_slot.base_id = Some(base_id);
            free_slot.respawn_timer_sec = 0.0;
        }
    }

    // 3. Для пустых слотов тикаем таймер и запрашиваем `RoomAction::SpawnHive`.
    for (idx, slot) in state.hive_slots.iter_mut().enumerate() {
        if slot.base_id.is_some() {
            continue;
        }
        slot.respawn_timer_sec -= dt_sec;
        if slot.respawn_timer_sec <= 0.0 {
            actions.push(RoomAction::SpawnHive {
                slot_index: idx as u8,
            });
            slot.respawn_timer_sec = HIVE_SPAWN_RETRY_SEC;
        }
    }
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
