//! Приоритетный ремонт повреждённых зданий PvP-бота (`Hq > Node > Turret > Barracks > прочее`).
//! Работает строго поверх `&BotView` и предвычисленного `&EnergyBudget`.

use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use stratio_types::{BuildingKind, SlotId};

use super::budget::EnergyBudget;
use super::perception::BotView;

/// Веса приоритета ремонта модулей (умножаются на долю потерянного HP `1.0 - hp_ratio`).
const REPAIR_WEIGHT_HQ: f32 = 5.0;
const REPAIR_WEIGHT_NODE: f32 = 3.5;
const REPAIR_WEIGHT_TURRET_BASE: f32 = 2.0;
const REPAIR_WEIGHT_BARRACKS: f32 = 1.5;
const REPAIR_WEIGHT_OTHER: f32 = 1.0;

/// Кандидат на ремонт с вычисленным приоритетом.
struct RepairCandidate {
    slot: SlotId,
    score: f32,
}

/// Выбирает самое приоритетное повреждённое здание для ремонта (`GameCommand::Repair`).
/// В бою чинит только Ядро, Узлы и (при высоком `preservation`) Турели.
pub fn pick_action(
    view: &BotView<'_>,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let pres = arch.character.preservation;
    if pres <= balance.ai.base_build.escape_min_preservation || budget.spendable <= 1.0 {
        return None;
    }
    let range = balance.ai.base_build.repair_hp_range;
    let hp_threshold = range[0] + (range[1] - range[0]) * pres;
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
        if budget.in_combat {
            match b.kind {
                BuildingKind::Hq | BuildingKind::Node => {}
                BuildingKind::Turret
                    if pres >= balance.ai.base_build.repair_turret_combat_min_pres => {}
                _ => continue,
            }
        }
        let repair_cost = (b.max_hp - b.hp) * balance.economy.repair_energy_per_hp;
        let critical_hq = b.kind == BuildingKind::Hq && ratio < 0.35;
        if budget.in_combat && !critical_hq {
            // В бою запускаем ремонт только если он полностью помещается в `spendable`
            // и не залезает в боевой резерв турелей и побега ТП.
            if budget.spendable < repair_cost {
                continue;
            }
        } else if budget.spendable < repair_cost * balance.ai.base_build.repair_partial_min_ratio {
            continue;
        }
        let kind_weight = match b.kind {
            BuildingKind::Hq => REPAIR_WEIGHT_HQ,
            BuildingKind::Node => REPAIR_WEIGHT_NODE,
            BuildingKind::Turret => REPAIR_WEIGHT_TURRET_BASE + pres,
            BuildingKind::Barracks => REPAIR_WEIGHT_BARRACKS,
            _ => REPAIR_WEIGHT_OTHER,
        };
        let score = kind_weight * (1.0 - ratio);
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(RepairCandidate { slot, score });
        }
    }
    best.map(|cand| GameCommand::Repair { slot: cand.slot })
}
