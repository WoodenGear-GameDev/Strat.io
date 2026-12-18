//! Оркестратор PvP-ботов: хранит личную память `BotMemory` (вне `WorldState`),
//! строит честный срез `BotView` через `perception::build_view` и обновляет гистерезис боеготовности.

mod builder;
mod economy_ai;
mod missions;
mod mobility;
mod perception;
mod placement;
mod turrets;

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::TAU;

use crate::building::{BuildingKind, SlotId};
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone::SquadOrder;
use crate::economy;
use crate::movement;
use crate::world::{self, GameCommand, WorldState};

use missions::SquadMission;
use perception::{BotView, SeenBase};

/// Доменная соль потока случайности PvP-ботов (архетипы, фазовый сдвиг, углы разведки, ТП).
const PVP_BOT_SALT: u64 = 0xD1B5_4A32_D192_ED03;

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

/// Одноразовое намерение построить `kind` в только что освобождённый через `Sell` целый гекс `slot`.
#[derive(Clone, Copy)]
pub struct PendingReplace {
    pub slot: SlotId,
    pub kind: BuildingKind,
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
    pub pending_replace: Option<PendingReplace>,
    pub seen_bases: BTreeMap<u32, SeenBase>,
    pub prev_hp_ratio: f32,
    pub hp_loss_per_sec: f32,
    pub combat_ready: bool,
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
    pub fn with_seed(match_seed: u64) -> Self {
        Self {
            memories: HashMap::new(),
            rng_seed: world::mix_seed(match_seed ^ PVP_BOT_SALT),
        }
    }

    /// Возвращает индекс архетипа живого (или только что погибшего в этом тике) PvP-бота
    /// в `balance.ai.archetypes`, либо `None`, если `bot_id` не является PvP-ботом.
    pub fn archetype_index(&self, bot_id: u32) -> Option<usize> {
        self.memories.get(&bot_id).map(|mem| mem.archetype_idx)
    }
}

/// Выполняет шаг восприятия и принятия решений (`1` команда за цикл) для всех живых PvP-ботов.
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
        let mem = state.memories.entry(bot_id).or_insert_with(|| BotMemory {
            archetype_idx: pick_archetype_index(balance, &mut state.rng_seed),
            decision_timer_sec: next_unit_f32(&mut state.rng_seed) * pacing.decision_interval_sec,
            barracks_adapt_timer_sec: balance.ai.base_build.barracks_adapt_interval_sec,
            turret_mode_cooldown_sec: 0.0,
            teleport_cooldown_sec: 0.0,
            focus: FocusArea::Base,
            actions_in_focus: 0,
            last_build_tool: None,
            pending_replace: None,
            seen_bases: BTreeMap::new(),
            prev_hp_ratio: 1.0,
            hp_loss_per_sec: 0.0,
            combat_ready: true,
            mission: SquadMission::Rally,
            mission_score: 0.0,
            mission_hold_sec: 0.0,
            last_order_age_sec: balance.ai.tactics.order_antispam_sec,
            scout_angle: next_unit_f32(&mut state.rng_seed) * TAU,
        });

        let view = perception::build_view(world, base, &mut mem.seen_bases, dt_sec, balance);
        update_combat_readiness(&view, mem, dt_sec, balance);
        mem.barracks_adapt_timer_sec = (mem.barracks_adapt_timer_sec - dt_sec).max(0.0);
        mem.turret_mode_cooldown_sec = (mem.turret_mode_cooldown_sec - dt_sec).max(0.0);
        mem.teleport_cooldown_sec = (mem.teleport_cooldown_sec - dt_sec).max(0.0);
        mem.mission_hold_sec = (mem.mission_hold_sec - dt_sec).max(0.0);
        mem.last_order_age_sec += dt_sec;

        let arch = &balance.ai.archetypes[mem.archetype_idx];
        let urgent_defend = is_urgent_home_threat(&view, mem, arch, balance);
        if urgent_defend
            && !matches!(base.squad.order, SquadOrder::None)
            && mem.mission != SquadMission::DefendHome
        {
            mem.focus = FocusArea::Squad;
            mem.decision_timer_sec = 0.0;
        }

        mem.decision_timer_sec -= dt_sec;
        if mem.decision_timer_sec > 0.0 {
            continue;
        }

        // До `max_actions_per_focus` (`3`) действий подряд в одном контуре, затем перевод взгляда.
        let prefer_squad = if urgent_defend && mem.mission != SquadMission::DefendHome {
            true
        } else if mem.actions_in_focus >= pacing.max_actions_per_focus {
            mem.focus == FocusArea::Base
        } else {
            mem.focus == FocusArea::Squad
        };

        let pick_base = |mem: &mut BotMemory, rng: &mut u64| {
            if mem.teleport_cooldown_sec <= 0.0
                && let Some(cmd) = mobility::pick_teleport(&view, mem, arch, rng, balance)
            {
                mem.teleport_cooldown_sec = pacing.teleport_cooldown_sec;
                return Some((FocusArea::Base, cmd, None, false));
            }
            if mem.turret_mode_cooldown_sec <= 0.0
                && let Some(cmd) = turrets::pick_action(&view, arch, balance)
            {
                mem.turret_mode_cooldown_sec = pacing.turret_mode_cooldown_sec;
                return Some((FocusArea::Base, cmd, None, false));
            }
            if let Some(cmd) = mobility::pick_move(&view, mem, arch, balance) {
                return Some((FocusArea::Base, cmd, None, false));
            }
            economy_ai::pick_action(&view, mem, arch, balance)
                .map(|(cmd, is_up)| (FocusArea::Base, cmd, is_up.then_some(BuildTool::Upgrade), false))
                .or_else(|| {
                    builder::pick_action(&view, mem, arch, balance)
                        .map(|(cmd, tool)| (FocusArea::Base, cmd, tool, false))
                })
        };

        let chosen = if prefer_squad {
            if let Some((cmd, was_urgent)) =
                missions::pick_action(&view, mem, arch, urgent_defend, balance)
            {
                Some((FocusArea::Squad, cmd, None, was_urgent))
            } else {
                pick_base(mem, &mut state.rng_seed)
            }
        } else if let Some(res) = pick_base(mem, &mut state.rng_seed) {
            Some(res)
        } else {
            missions::pick_action(&view, mem, arch, urgent_defend, balance)
                .map(|(cmd, was_urgent)| (FocusArea::Squad, cmd, None, was_urgent))
        };

        if let Some((target_focus, cmd, build_tool, was_urgent_defend)) = chosen {
            commands.push((bot_id, cmd));

            if was_urgent_defend {
                // После экстренного отзыва быстро возвращаем фокус на `Base` для ремонта/побега.
                mem.focus = FocusArea::Base;
                mem.actions_in_focus = 0;
                mem.decision_timer_sec = pacing.urgent_return_to_base_sec;
                continue;
            }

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

/// Единый детерминированный ГПСЧ модуля `pvp_bot` (`[0.0, 1.0)`).
pub fn next_unit_f32(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (((z ^ (z >> 31)) >> 40) as f32) / ((1u32 << 24) as f32)
}

/// Проверяет реальную экстренную угрозу базе: серьёзная скорость потери HP (`hp_loss_per_sec`)
/// ИЛИ перевес видимых вражеских дронов у базы над суммарной силой своих турелей.
fn is_urgent_home_threat(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> bool {
    let loss_threshold = 0.02 + 0.03 * (1.0 - arch.character.preservation);
    if mem.hp_loss_per_sec >= loss_threshold {
        return true;
    }
    let scan_r = movement::zone_radius(view.me.grid.hq_level(), balance) + 320.0;
    let enemy_near: f32 = view
        .enemy_drones
        .iter()
        .filter(|d| (d.pos.x - view.me.x).hypot(d.pos.y - view.me.y) <= scan_r)
        .map(|d| perception::drone_power(d.kind, balance))
        .sum();
    if enemy_near <= 0.0 {
        return false;
    }
    let my_turret_power: f32 = view
        .me
        .grid
        .buildings()
        .values()
        .filter(|b| b.turret_mode().is_some())
        .map(|b| perception::turret_power_of_level(b.level, balance))
        .sum();
    enemy_near > my_turret_power.max(2.0)
}

/// Обновляет `hp_loss_per_sec` и флаг боеготовности `combat_ready` по гистерезису из `balance/ai.toml`.
fn update_combat_readiness(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let mut hp_sum = 0.0_f32;
    let mut max_hp_sum = 0.0_f32;
    for b in view.me.grid.buildings().values() {
        hp_sum += b.hp;
        max_hp_sum += b.max_hp;
    }
    let hp_ratio = if max_hp_sum > 0.0 {
        hp_sum / max_hp_sum
    } else {
        1.0
    };
    let inst_loss = if dt_sec > 1e-4 {
        ((mem.prev_hp_ratio - hp_ratio) / dt_sec).max(0.0)
    } else {
        0.0
    };
    // Плавное экспоненциальное сглаживание скорости потери HP, чтобы одиночный выстрел не срывал отряд.
    mem.hp_loss_per_sec = mem.hp_loss_per_sec * 0.75 + inst_loss * 0.25;
    mem.prev_hp_ratio = hp_ratio;

    let cap = economy::energy_cap(&view.me.grid, balance).max(1.0);
    let energy_ratio = view.me.economy.energy / cap;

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
