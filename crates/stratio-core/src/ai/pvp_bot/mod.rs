//! Оркестратор PvP-ботов: хранит личную память `BotMemory` (вне `WorldState`),
//! строит честный срез `BotView` через `perception::build_view` и обновляет гистерезис боеготовности.

mod barracks;
mod budget;
mod builder;
mod memory;
mod missions;
mod mobility;
mod perception;
mod placement;
mod positioning;
mod power;
mod repair;
mod target_select;
mod turrets;

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::TAU;

use crate::arena;
use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::spatial::{self, QueryStamp, SpatialGrid};
use crate::world::{SquadOrder, WorldState};

use memory::{BotMemory, FocusArea};
use missions::SquadMission;
use perception::BotView;

/// Доменная соль потока случайности PvP-ботов (архетипы, фазовый сдвиг, углы разведки, ТП).
const PVP_BOT_SALT: u64 = 0xD1B5_4A32_D192_ED03;

/// Хранилище памяти всех живых PvP-ботов в комнате и переиспользуемых сеток видимости.
pub struct PvpBotState {
    memories: HashMap<u32, BotMemory>,
    /// Сохранённые индексы архетипов после разморозки мира (чтобы боты не меняли характер).
    saved_archetypes: HashMap<u32, usize>,
    rng_seed: u64,
    drone_grid: SpatialGrid<usize>,
    crystal_grid: SpatialGrid<usize>,
    stamp: QueryStamp,
}

impl PvpBotState {
    pub fn with_seed(balance: &BalanceConfig, match_seed: u64) -> Self {
        let mut rng_seed = match_seed ^ PVP_BOT_SALT;
        arena::next_u64(&mut rng_seed);
        let w = &balance.world;
        Self {
            memories: HashMap::new(),
            saved_archetypes: HashMap::new(),
            rng_seed,
            drone_grid: SpatialGrid::new(w.map_radius, spatial::SPATIAL_CELL_SIZE),
            crystal_grid: SpatialGrid::new(w.map_radius, spatial::SPATIAL_CELL_SIZE),
            stamp: QueryStamp::new(),
        }
    }

    /// Возвращает `(rng_seed, [(bot_id, archetype_idx), ...])` для сохранения локального мира.
    pub(super) fn snapshot(&self) -> (u64, Vec<(u32, usize)>) {
        let mut archetypes: Vec<(u32, usize)> = self
            .memories
            .iter()
            .map(|(&id, mem)| (id, mem.archetype_idx))
            .collect();
        for (&id, &arch_idx) in &self.saved_archetypes {
            if !self.memories.contains_key(&id) {
                archetypes.push((id, arch_idx));
            }
        }
        archetypes.sort_unstable_by_key(|(id, _)| *id);
        (self.rng_seed, archetypes)
    }

    /// Восстанавливает состояние PvP-ботов из сохранённого среза.
    pub(super) fn from_snapshot(
        balance: &BalanceConfig,
        rng_seed: u64,
        bot_archetypes: Vec<(u32, usize)>,
    ) -> Self {
        let w = &balance.world;
        let max_arch = balance.ai.archetypes.len();
        let saved_archetypes = bot_archetypes
            .into_iter()
            .filter(|(_, idx)| *idx < max_arch)
            .collect();
        Self {
            memories: HashMap::new(),
            saved_archetypes,
            rng_seed,
            drone_grid: SpatialGrid::new(w.map_radius, spatial::SPATIAL_CELL_SIZE),
            crystal_grid: SpatialGrid::new(w.map_radius, spatial::SPATIAL_CELL_SIZE),
            stamp: QueryStamp::new(),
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

    // Собираем сетки дронов и кристаллов один раз за тик для всех ботов (zero-alloc).
    state.drone_grid.clear();
    for (idx, d) in world.drones.items.iter().enumerate() {
        state.drone_grid.insert(idx, d.x, d.y, 0.0);
    }
    state.crystal_grid.clear();
    for (idx, c) in world.crystals.items.iter().enumerate() {
        if c.hp > 0.0 {
            state.crystal_grid.insert(idx, c.x, c.y, c.radius);
        }
    }

    let pacing = &balance.ai.pacing;
    for bot_id in bot_ids {
        let Some(base) = world.bases.get(&bot_id) else {
            continue;
        };
        let mem = state.memories.entry(bot_id).or_insert_with(|| BotMemory {
            archetype_idx: state
                .saved_archetypes
                .remove(&bot_id)
                .unwrap_or_else(|| pick_archetype_index(balance, &mut state.rng_seed)),
            decision_timer_sec: arena::next_unit_f32(&mut state.rng_seed) * pacing.decision_interval_sec,
            barracks_adapt_timer_sec: balance.ai.base_build.barracks_adapt_interval_sec,
            turret_mode_cooldown_sec: 0.0,
            teleport_cooldown_sec: 0.0,
            focus: FocusArea::Base,
            actions_in_focus: 0,
            pending_replace: None,
            move_goal: None,
            seen_bases: BTreeMap::new(),
            prev_total_hp: 0.0,
            combat_peak_hp: 0.0,
            combat_retained_ratio: 1.0,
            hp_loss_per_sec: 0.0,
            combat_ready: true,
            mission: SquadMission::Rally,
            mission_score: 0.0,
            mission_hold_sec: 0.0,
            last_order_age_sec: balance.ai.missions.order_antispam_sec,
            scout_angle: arena::next_unit_f32(&mut state.rng_seed) * TAU,
        });

        let view = perception::build_view(
            world,
            base,
            &state.drone_grid,
            &state.crystal_grid,
            &mut state.stamp,
            &mut mem.seen_bases,
            dt_sec,
            balance,
        );
        update_combat_readiness(&view, mem, dt_sec, balance);
        mem.barracks_adapt_timer_sec = (mem.barracks_adapt_timer_sec - dt_sec).max(0.0);
        mem.turret_mode_cooldown_sec = (mem.turret_mode_cooldown_sec - dt_sec).max(0.0);
        mem.teleport_cooldown_sec = (mem.teleport_cooldown_sec - dt_sec).max(0.0);
        mem.mission_hold_sec = (mem.mission_hold_sec - dt_sec).max(0.0);
        if let Some(goal) = &mut mem.move_goal {
            goal.hold_sec = (goal.hold_sec - dt_sec).max(0.0);
        }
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

        // Бюджет энергии вычисляется 1 раз и переиспользуется в `mobility`, `turrets`, `repair` и `builder`.
        let budget = budget::compute_energy_budget(base, arch, balance);

        // До `max_actions_per_focus` (`3`) действий подряд в одном контуре, затем перевод взгляда.
        let prefer_squad = if urgent_defend && mem.mission != SquadMission::DefendHome {
            true
        } else if mem.actions_in_focus >= pacing.max_actions_per_focus {
            mem.focus == FocusArea::Base
        } else {
            mem.focus == FocusArea::Squad
        };

        let pick_base = |mem: &mut BotMemory, rng: &mut u64| {
            // Экстренный апгрейд Ядра ради 15-секундного щита приоритетнее побега и паузы ТП.
            if let Some(cmd) = builder::pick_emergency_hq_upgrade(base, balance) {
                return Some((FocusArea::Base, cmd, false));
            }
            positioning::update_goal(&view, mem, arch, balance);
            if let Some(cmd) =
                mobility::step_towards_goal(&view, mem, &budget, true, rng, balance)
            {
                return Some((FocusArea::Base, cmd, false));
            }
            // Во время прицеливания (`teleport_aiming`) или зарядки Гиперпрыжка база копит энергию
            // и не тратит циклы на спящие турели, ремонт или стройку.
            if base.is_energy_paused() {
                return None;
            }
            if mem.turret_mode_cooldown_sec <= 0.0
                && let Some(cmd) = turrets::pick_action(&view, mem, &budget, arch, balance)
            {
                mem.turret_mode_cooldown_sec = pacing.turret_mode_cooldown_sec;
                return Some((FocusArea::Base, cmd, false));
            }
            if let Some(cmd) =
                mobility::step_towards_goal(&view, mem, &budget, false, rng, balance)
            {
                return Some((FocusArea::Base, cmd, false));
            }
            repair::pick_action(&view, &budget, arch, balance)
                .or_else(|| barracks::pick_action(&view, mem, arch, balance))
                .or_else(|| builder::pick_action(&view, mem, &budget, arch, balance))
                .map(|cmd| (FocusArea::Base, cmd, false))
        };

        let chosen = if prefer_squad {
            if let Some((cmd, was_urgent)) =
                missions::pick_action(&view, mem, arch, urgent_defend, balance)
            {
                Some((FocusArea::Squad, cmd, was_urgent))
            } else {
                pick_base(mem, &mut state.rng_seed)
            }
        } else if let Some(res) = pick_base(mem, &mut state.rng_seed) {
            Some(res)
        } else {
            missions::pick_action(&view, mem, arch, urgent_defend, balance)
                .map(|(cmd, was_urgent)| (FocusArea::Squad, cmd, was_urgent))
        };

        if let Some((target_focus, cmd, was_urgent_defend)) = chosen {
            // Стройка и апгрейд используют единый амортизированный КД (`build_action_sec`),
            // чтобы не наказывать бота за отсутствие кластерной группировки инструментов.
            let is_build_action =
                matches!(cmd, GameCommand::Build { .. } | GameCommand::Upgrade { .. });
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
                match target_focus {
                    FocusArea::Base => pacing.focus_pan_to_base_sec,
                    FocusArea::Squad => pacing.focus_pan_to_squad_sec,
                }
            } else {
                mem.actions_in_focus = mem.actions_in_focus.saturating_add(1);
                if is_build_action {
                    pacing.build_action_sec
                } else {
                    pacing.decision_interval_sec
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
    let mut roll = arena::next_unit_f32(seed) * total_weight;
    for (idx, arch) in balance.ai.archetypes.iter().enumerate() {
        roll -= arch.weight.max(0.0);
        if roll <= 0.0 {
            return idx;
        }
    }
    balance.ai.archetypes.len().saturating_sub(1)
}

/// Проверяет реальную экстренную угрозу базе: серьёзная скорость потери HP (`hp_loss_per_sec`)
/// ИЛИ перевес видимых вражеских дронов у базы над локальной обороной дома (`my_base_defense`).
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
    let scan_r = arena::zone_radius(view.me.grid.hq_level(), balance) + 320.0;
    let enemy_near = power::drones_power_near(
        &view.enemy_drones,
        perception::Point { x: view.me.x, y: view.me.y },
        scan_r,
        balance,
    );
    if enemy_near <= 0.0 {
        return false;
    }
    enemy_near > power::my_base_defense(view, balance).max(2.0)
}

/// Обновляет опорное довоенное здоровье, `combat_retained_ratio`, `hp_loss_per_sec` и флаг `combat_ready`.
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

    // В мирное время или при росте суммарного HP (стройка/ремонт) обновляем довоенное опорное здоровье.
    // Во время боя оно заморожено, поэтому снос модулей фокусом честно роняет `combat_retained_ratio`.
    let in_damage_window =
        view.me.combat.last_attacked_sec < balance.ai.mobility.escape_combat_window_sec;
    if mem.prev_total_hp <= 0.0 {
        mem.prev_total_hp = hp_sum;
        mem.combat_peak_hp = hp_sum;
    } else if !in_damage_window || hp_sum > mem.combat_peak_hp {
        mem.combat_peak_hp = hp_sum;
    }

    mem.combat_retained_ratio = if mem.combat_peak_hp > 0.0 {
        (hp_sum / mem.combat_peak_hp).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let inst_loss = if dt_sec > 1e-4 && mem.combat_peak_hp > 0.0 {
        ((mem.prev_total_hp - hp_sum) / mem.combat_peak_hp / dt_sec).max(0.0)
    } else {
        0.0
    };
    // Плавное экспоненциальное сглаживание скорости потери HP, чтобы одиночный выстрел не срывал отряд.
    mem.hp_loss_per_sec = mem.hp_loss_per_sec * 0.75 + inst_loss * 0.25;
    mem.prev_total_hp = hp_sum;

    let cap = building::energy_cap(&view.me.grid, balance).max(1.0);
    let energy_ratio = view.me.economy.energy() / cap;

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
