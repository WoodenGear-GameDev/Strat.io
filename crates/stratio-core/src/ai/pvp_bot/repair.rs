//! Приоритетный ремонт повреждённых зданий PvP-бота с учётом реального каскадного обрушения.
//! Работает строго поверх `&BotView` и предвычисленного `&EnergyBudget`.

use std::collections::BTreeSet;

use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::world::PlayerBase;
use stratio_types::{AxialCoord, BuildingKind, SlotId};

use super::budget::EnergyBudget;
use super::perception::BotView;
use super::target_select;

/// Веса приоритета ремонта модулей (умножаются на долю потерянного HP `1.0 - hp_ratio`).
const REPAIR_WEIGHT_HQ: f32 = 5.0;
const REPAIR_WEIGHT_NODE_BASE: f32 = 1.5;
const REPAIR_WEIGHT_ENGINE_BASE: f32 = 2.0;
const REPAIR_WEIGHT_COMBAT_BASE: f32 = 1.5;
const REPAIR_WEIGHT_COMBAT_ROLE_SPAN: f32 = 1.5;
const REPAIR_WEIGHT_GENERATOR: f32 = 1.0;
/// Максимальный бонус к весу за долю базы, зависящую от этого модуля, и потолок веса для не-Ядра.
const REPAIR_CASCADE_MAX_BONUS: f32 = 2.5;
const REPAIR_NON_HQ_MAX_WEIGHT: f32 = 4.0;

/// Кандидат на ремонт с вычисленным приоритетом.
struct RepairCandidate {
    slot: SlotId,
    score: f32,
}

/// Предвычисленный снимок графа своей базы для быстрого расчёта каскада при ремонте.
struct BaseCascadeContext {
    hq_lv: u8,
    all_slots: BTreeSet<SlotId>,
    all_node_slots: BTreeSet<SlotId>,
    full_open: BTreeSet<AxialCoord>,
    total_non_hq_weight: f32,
}

/// Выбирает самое приоритетное повреждённое здание для ремонта (`GameCommand::Repair`).
/// В бою пропускает только одиночные Генераторы на краю (генератор-мостик чинится);
/// вес Узла и любого «мостика» растёт пропорционально доле базы, которая отвалится при их потере,
/// а боевой порог энергии плавно снижается с ростом побитости и важности модуля.
pub fn pick_action(
    view: &BotView<'_>,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let pres = arch.character.preservation;
    if budget.spendable <= 1.0 {
        return None;
    }
    let range = balance.ai.base_build.repair_hp_range;
    let hp_threshold = range[0] + (range[1] - range[0]) * pres;
    let base_min = balance.ai.base_build.repair_partial_min_ratio;
    let mut cascade_ctx: Option<BaseCascadeContext> = None;
    let mut best: Option<RepairCandidate> = None;

    for (&slot, b) in base.grid.buildings() {
        if !building::can_start_repair(&base.grid, &base.economy, slot, balance)
            || b.max_hp <= 0.0
        {
            continue;
        }
        let ratio = b.hp / b.max_hp;
        if ratio >= hp_threshold {
            continue;
        }

        // Для не-Ядра считаем, какая доля базы реально обрушится при потере этого модуля.
        let (has_cascade, cascade_share) = if b.kind == BuildingKind::Hq {
            (false, 0.0)
        } else {
            let ctx = cascade_ctx.get_or_insert_with(|| build_cascade_context(base, arch));
            let (lost_count, lost_weight) = cascade_loss_without(slot, b.kind, base, ctx, arch);
            let share = if ctx.total_non_hq_weight > 0.0 {
                (lost_weight / ctx.total_non_hq_weight).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (lost_count > 0, share)
        };

        // В бою пропускаем дешёвые Генераторы на краю, но спасаем генератор-мостик, держащий ветку.
        if budget.in_combat && b.kind == BuildingKind::Generator && !has_cascade {
            continue;
        }

        let effective_weight = if b.kind == BuildingKind::Hq {
            REPAIR_WEIGHT_HQ
        } else {
            let base_weight = base_module_weight(b.kind, arch);
            (base_weight + cascade_share * REPAIR_CASCADE_MAX_BONUS).min(REPAIR_NON_HQ_MAX_WEIGHT)
        };

        let repair_cost = (b.max_hp - b.hp) * balance.economy.repair_energy_per_hp;
        // В бою требуем тем меньше свободной энергии (от 100% до `base_min`), чем срочнее и важнее модуль.
        let min_ratio = if budget.in_combat {
            let priority = (effective_weight / REPAIR_WEIGHT_HQ).clamp(0.0, 1.0);
            let urgency = ((1.0 - ratio) + priority) * 0.5;
            base_min + (1.0 - base_min) * (1.0 - urgency)
        } else {
            base_min
        };
        if budget.spendable < repair_cost * min_ratio {
            continue;
        }

        let score = effective_weight * (1.0 - ratio);
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(RepairCandidate { slot, score });
        }
    }
    best.map(|cand| GameCommand::Repair { slot: cand.slot })
}

/// Базовый вес ремонта одного модуля без учёта каскада, с привязкой к специализации архетипа.
fn base_module_weight(kind: BuildingKind, arch: &BotArchetypeConfig) -> f32 {
    match kind {
        BuildingKind::Hq => REPAIR_WEIGHT_HQ,
        BuildingKind::Node => REPAIR_WEIGHT_NODE_BASE,
        BuildingKind::Engine => REPAIR_WEIGHT_ENGINE_BASE + arch.character.mobility_drive,
        BuildingKind::Turret => {
            REPAIR_WEIGHT_COMBAT_BASE + arch.role.turret_share * REPAIR_WEIGHT_COMBAT_ROLE_SPAN
        }
        BuildingKind::Barracks => {
            REPAIR_WEIGHT_COMBAT_BASE
                + (1.0 - arch.role.turret_share) * REPAIR_WEIGHT_COMBAT_ROLE_SPAN
        }
        BuildingKind::Generator => REPAIR_WEIGHT_GENERATOR,
    }
}

/// Собирает граф слотов и суммарный вес не-Ядро модулей своей базы один раз за цикл решения.
fn build_cascade_context(base: &PlayerBase, arch: &BotArchetypeConfig) -> BaseCascadeContext {
    let hq_lv = base.grid.hq_level();
    let mut all_slots = BTreeSet::new();
    let mut all_node_slots = BTreeSet::new();
    let mut total_non_hq_weight = 0.0_f32;
    for (&slot, b) in base.grid.buildings() {
        all_slots.insert(slot);
        if b.kind == BuildingKind::Node {
            all_node_slots.insert(slot);
        }
        if b.kind != BuildingKind::Hq {
            total_non_hq_weight += base_module_weight(b.kind, arch);
        }
    }
    let base_nodes: Vec<AxialCoord> = all_node_slots.iter().map(|s| s.coord()).collect();
    let full_open = building::compute_open_hexes(hq_lv, &base_nodes);
    BaseCascadeContext {
        hq_lv,
        all_slots,
        all_node_slots,
        full_open,
        total_non_hq_weight,
    }
}

/// Возвращает `(число_отвалившихся_зданий, сумма_их_базовых_весов)` при потере `target_slot`.
fn cascade_loss_without(
    target_slot: SlotId,
    target_kind: BuildingKind,
    base: &PlayerBase,
    ctx: &BaseCascadeContext,
    arch: &BotArchetypeConfig,
) -> (usize, f32) {
    let mut alive = ctx.all_slots.clone();
    alive.remove(&target_slot);

    let mut narrowed_open: Option<BTreeSet<AxialCoord>> = if target_kind == BuildingKind::Node {
        let rem_nodes: Vec<AxialCoord> = ctx
            .all_node_slots
            .iter()
            .filter(|&&s| s != target_slot)
            .map(|s| s.coord())
            .collect();
        Some(building::compute_open_hexes(ctx.hq_lv, &rem_nodes))
    } else {
        None
    };

    loop {
        let open_hexes = narrowed_open.as_ref().unwrap_or(&ctx.full_open);
        let reachable = target_select::find_reachable_visible(&alive, open_hexes);
        if reachable.len() == alive.len() {
            break;
        }
        let lost_node = alive
            .difference(&reachable)
            .any(|slot| ctx.all_node_slots.contains(slot));
        alive = reachable;
        if !lost_node {
            break;
        }
        let rem_nodes: Vec<AxialCoord> = ctx
            .all_node_slots
            .iter()
            .filter(|slot| alive.contains(slot))
            .map(|s| s.coord())
            .collect();
        narrowed_open = Some(building::compute_open_hexes(ctx.hq_lv, &rem_nodes));
    }

    let mut lost_count = 0usize;
    let mut lost_weight = 0.0_f32;
    for (&slot, b) in base.grid.buildings() {
        if slot == target_slot || alive.contains(&slot) {
            continue;
        }
        lost_count += 1;
        lost_weight += base_module_weight(b.kind, arch);
    }
    (lost_count, lost_weight)
}
