//! Модуль PvP-ботов: память, выбор архетипа, гистерезис боеготовности и человеческий темп.
//! Опирается на docs/architecture.md §9 и balance/ai.toml: `1` команда за цикл,
//! честный фокус `Base` / `Squad` с паузами перевода взгляда и смены инструмента стройки.

mod build;
mod mobility;
mod tactics;

use std::collections::HashMap;

use crate::config::BalanceConfig;
use crate::drone::SquadOrder;
use crate::economy;
use crate::movement;
use crate::world::{GameCommand, PlayerBase, WorldState};

use tactics::{SeenBase, SquadMission};

/// Текущий контур внимания бота (имитация положения камеры игрока).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FocusArea {
    Base,
    Squad,
}

/// Инструмент панели стройки/апгрейда (для задержки `build_same_tool_sec` vs `build_switch_tool_sec`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildTool {
    Generator,
    Turret,
    Barracks,
    Node,
    Engine,
    Upgrade,
}

/// Персональная память одного PvP-бота (живёт внутри `AiState`, вне `WorldState`).
pub struct BotMemory {
    pub archetype_idx: usize,
    pub decision_timer_sec: f32,
    pub barracks_adapt_timer_sec: f32,
    pub turret_mode_cooldown_sec: f32,
    pub teleport_cooldown_sec: f32,
    pub focus: FocusArea,
    pub actions_in_focus: u8,
    pub last_build_tool: Option<BuildTool>,
    pub combat_ready: bool,
    pub seen_bases: HashMap<u32, SeenBase>,
    pub mission: SquadMission,
    pub mission_score: f32,
    pub mission_hold_sec: f32,
    pub last_order_age_sec: f32,
    pub scout_angle: f32,
}

/// Хранилище памяти всех живых PvP-ботов в комнате.
pub struct PvpBotState {
    memories: HashMap<u32, BotMemory>,
    rng_seed: u64,
}

impl PvpBotState {
    pub fn new() -> Self {
        Self {
            memories: HashMap::new(),
            rng_seed: 0xD1B5_4A32_D192_ED03,
        }
    }
}

/// Выполняет один шаг всех живых PvP-ботов (`1` команда за цикл с человеческим темпом).
pub fn step(
    world: &WorldState,
    state: &mut PvpBotState,
    dt_sec: f32,
    balance: &BalanceConfig,
    commands: &mut Vec<(u32, GameCommand)>,
) {
    if balance.ai.archetypes.is_empty() {
        return;
    }

    state
        .memories
        .retain(|id, _| world.bases.get(id).is_some_and(|b| b.is_bot()));

    let mut bot_ids: Vec<u32> = world
        .bases
        .values()
        .filter(|b| b.is_bot())
        .map(|b| b.id)
        .collect();
    bot_ids.sort_unstable();

    let pacing = &balance.ai.pacing;
    for bot_id in bot_ids {
        let Some(base) = world.bases.get(&bot_id) else {
            continue;
        };
        let mem = state.memories.entry(bot_id).or_insert_with(|| {
            let archetype_idx = pick_archetype_index(balance, &mut state.rng_seed);
            // Разносим первый тик принятия решений, чтобы все 15 ботов не думали синхронно в один тик.
            let initial_delay = next_unit_f32(&mut state.rng_seed) * pacing.decision_interval_sec;
            let scout_angle = next_unit_f32(&mut state.rng_seed) * std::f32::consts::TAU;
            BotMemory {
                archetype_idx,
                decision_timer_sec: initial_delay,
                barracks_adapt_timer_sec: balance.ai.base_build.barracks_adapt_interval_sec,
                turret_mode_cooldown_sec: 0.0,
                teleport_cooldown_sec: 0.0,
                focus: FocusArea::Base,
                actions_in_focus: 0,
                last_build_tool: None,
                combat_ready: true,
                seen_bases: HashMap::new(),
                mission: SquadMission::Rally,
                mission_score: 0.0,
                mission_hold_sec: 0.0,
                last_order_age_sec: balance.ai.tactics.order_antispam_sec,
                scout_angle,
            }
        });

        update_combat_readiness(base, mem, balance);
        mem.barracks_adapt_timer_sec = (mem.barracks_adapt_timer_sec - dt_sec).max(0.0);
        mem.turret_mode_cooldown_sec = (mem.turret_mode_cooldown_sec - dt_sec).max(0.0);
        mem.teleport_cooldown_sec = (mem.teleport_cooldown_sec - dt_sec).max(0.0);
        mem.mission_hold_sec = (mem.mission_hold_sec - dt_sec).max(0.0);
        mem.last_order_age_sec += dt_sec;

        let vision = movement::collect_player_vision(
            base.id,
            base.x,
            base.y,
            &base.grid,
            &world.drones.items,
            balance,
        );
        tactics::update_vision_memory(world, base, &vision, mem, dt_sec, balance);

        // Экстренное прерывание паузы: база под огнём, а отряд в поле не в `DefendHome`.
        let urgent_defend = base.combat.last_attacked_sec < 1.0
            && !matches!(base.squad.order, SquadOrder::None)
            && mem.mission != SquadMission::DefendHome;
        if urgent_defend {
            mem.focus = FocusArea::Squad;
            mem.decision_timer_sec = 0.0;
        }

        mem.decision_timer_sec -= dt_sec;
        if mem.decision_timer_sec > 0.0 {
            continue;
        }

        let arch = &balance.ai.archetypes[mem.archetype_idx];
        // До `max_actions_per_focus` (`3`) действий подряд в текущем фокусе, затем перевод взгляда.
        let prefer_squad = if mem.actions_in_focus >= pacing.max_actions_per_focus {
            mem.focus == FocusArea::Base
        } else {
            mem.focus == FocusArea::Squad
        };

        let pick_base_cmd = |mem: &mut BotMemory, rng: &mut u64| {
            if let Some(cmd) = mobility::pick_action(world, base, &vision, mem, arch, rng, balance) {
                Some((FocusArea::Base, cmd, None))
            } else {
                build::pick_base_action(base, mem, arch, balance)
                    .map(|(cmd, tool)| (FocusArea::Base, cmd, tool))
            }
        };

        let chosen = if prefer_squad {
            if let Some(cmd) = tactics::pick_squad_action(world, base, &vision, mem, arch, balance) {
                Some((FocusArea::Squad, cmd, None))
            } else {
                pick_base_cmd(mem, &mut state.rng_seed)
            }
        } else if let Some(res) = pick_base_cmd(mem, &mut state.rng_seed) {
            Some(res)
        } else {
            tactics::pick_squad_action(world, base, &vision, mem, arch, balance)
                .map(|cmd| (FocusArea::Squad, cmd, None))
        };

        if let Some((target_focus, cmd, build_tool)) = chosen {
            commands.push((bot_id, cmd));

            let delay = if mem.focus != target_focus {
                mem.focus = target_focus;
                mem.actions_in_focus = 1;
                mem.last_build_tool = build_tool;
                match target_focus {
                    FocusArea::Base => pacing.focus_pan_to_base_sec,
                    FocusArea::Squad => pacing.focus_pan_to_squad_sec,
                }
            } else {
                mem.actions_in_focus = mem.actions_in_focus.saturating_add(1);
                match build_tool {
                    Some(tool) => {
                        let same = mem.last_build_tool == Some(tool);
                        mem.last_build_tool = Some(tool);
                        if same {
                            pacing.build_same_tool_sec
                        } else {
                            pacing.build_switch_tool_sec
                        }
                    }
                    None => pacing.decision_interval_sec,
                }
            };
            mem.decision_timer_sec = delay;
        } else {
            mem.decision_timer_sec = pacing.decision_interval_sec;
        }
    }
}

/// Обновляет флаг боеготовности базы `combat_ready` с гистерезисом из `balance/ai.toml`.
fn update_combat_readiness(base: &PlayerBase, mem: &mut BotMemory, balance: &BalanceConfig) {
    let mut hp_sum = 0.0_f32;
    let mut max_hp_sum = 0.0_f32;
    for b in base.grid.buildings().values() {
        hp_sum += b.hp;
        max_hp_sum += b.max_hp;
    }
    let hp_ratio = if max_hp_sum > 0.0 {
        hp_sum / max_hp_sum
    } else {
        1.0
    };
    let cap = economy::energy_cap(&base.grid, balance).max(1.0);
    let energy_ratio = base.economy.energy / cap;

    let pacing = &balance.ai.pacing;
    if mem.combat_ready {
        if hp_ratio < pacing.combat_ready_exit_hp {
            mem.combat_ready = false;
        }
    } else if hp_ratio >= pacing.combat_ready_enter_hp
        && energy_ratio >= pacing.combat_ready_enter_energy
    {
        mem.combat_ready = true;
    }
}

/// Взвешенно выбирает индекс архетипа из `balance.ai.archetypes` по полю `weight`.
fn pick_archetype_index(balance: &BalanceConfig, seed: &mut u64) -> usize {
    let total_weight: f32 = balance
        .ai
        .archetypes
        .iter()
        .map(|a| a.weight.max(0.0))
        .sum();
    if total_weight <= 0.0 {
        return 0;
    }
    let mut roll = next_unit_f32(seed) * total_weight;
    for (idx, arch) in balance.ai.archetypes.iter().enumerate() {
        roll -= arch.weight.max(0.0);
        if roll <= 0.0 {
            return idx;
        }
    }
    balance.ai.archetypes.len().saturating_sub(1)
}

fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn next_unit_f32(state: &mut u64) -> f32 {
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}
