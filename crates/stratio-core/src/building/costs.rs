//! Единые формулы ресурсов для сетки базы `BaseGrid`: потолок Энергии, пассивный доход,
//! цены стройки (`1.45^N`), апгрейда, возврата при продаже и пороги ремонта (`docs/architecture.md` §6).

use crate::config::BalanceConfig;
use crate::economy::{EconomyState, ResourceCost};
use crate::types::{BuildingKind, SlotId};

use super::model::{BaseGrid, Building};

/// Минимальный объём ремонта (HP), ниже которого микро-ремонт не запускается.
pub const MIN_REPAIR_HEAL_HP: f32 = 0.5;

/// Суммарный базовый лимит Энергии `energy_cap` по всем живым модулям базы.
pub fn energy_cap(grid: &BaseGrid, balance: &BalanceConfig) -> f32 {
    let mut total = 0.0;
    for building in grid.buildings().values() {
        total += balance.buildings.level(building.kind, building.level).energy_cap;
    }
    total
}

/// Эффективный потолок Энергии с учётом жёсткого ограничения Улья (`hive.energy_cap`).
pub fn effective_energy_cap(grid: &BaseGrid, is_hive: bool, balance: &BalanceConfig) -> f32 {
    let cap = energy_cap(grid, balance);
    if is_hive {
        cap.min(balance.pve.hive.energy_cap)
    } else {
        cap
    }
}

/// Суммарная пассивная генерация Энергии (в секунду) по всем живым модулям базы.
pub fn income_per_sec(grid: &BaseGrid, balance: &BalanceConfig) -> f32 {
    let mut total = 0.0;
    for building in grid.buildings().values() {
        total += balance
            .buildings
            .level(building.kind, building.level)
            .income_per_sec;
    }
    total
}

/// Стоимость постройки нового модуля Lv1 с экспоненциальным множителем `1.45^N`
/// для Эссенции Узлов и Движков (цена в Энергии всегда фиксирована).
pub fn build_cost(grid: &BaseGrid, kind: BuildingKind, balance: &BalanceConfig) -> ResourceCost {
    let lv1 = balance.buildings.level(kind, 1);
    let essence = match kind {
        BuildingKind::Node => {
            let count = grid.count_kind(BuildingKind::Node) as i32;
            (lv1.essence_cost * balance.buildings.node_cost_mult.powi(count)).round()
        }
        BuildingKind::Engine => {
            let count = grid.count_kind(BuildingKind::Engine) as i32;
            (lv1.essence_cost * balance.buildings.engine_cost_mult.powi(count)).round()
        }
        _ => lv1.essence_cost,
    };

    ResourceCost {
        energy: lv1.cost,
        essence,
    }
}

/// Фиксированная стоимость апгрейда модуля `kind` на целевой уровень `next_level` (`2` или `3`).
pub fn upgrade_cost(kind: BuildingKind, next_level: u8, balance: &BalanceConfig) -> ResourceCost {
    let spec = balance.buildings.level(kind, next_level);
    ResourceCost {
        energy: spec.cost,
        essence: spec.essence_cost,
    }
}

/// Возврат Энергии и Эссенции при добровольной продаже модуля (пропорционально `hp / max_hp`).
pub fn sell_refund(building: &Building, balance: &BalanceConfig) -> ResourceCost {
    let hp_ratio = if building.max_hp > 0.0 {
        (building.hp / building.max_hp).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ResourceCost {
        energy: building.energy_invested * balance.economy.sell_refund_ratio * hp_ratio,
        essence: building.essence_invested * balance.economy.essence_sell_refund_ratio * hp_ratio,
    }
}

/// Сколько HP можно вылечить при текущем запасе Энергии, если хватает хотя бы на `MIN_REPAIR_HEAL_HP`.
pub fn repair_heal_amount(
    missing_hp: f32,
    available_energy: f32,
    balance: &BalanceConfig,
) -> Option<f32> {
    if missing_hp <= 0.0 {
        return None;
    }
    let energy_per_hp = balance.economy.repair_energy_per_hp;
    let heal = missing_hp.min(available_energy / energy_per_hp);
    (heal >= MIN_REPAIR_HEAL_HP.min(missing_hp)).then_some(heal)
}

/// Единая проверка доступности ремонта (используется и в `building::start_repair`, и в HUD `stratio-wasm`).
pub fn can_start_repair(
    grid: &BaseGrid,
    economy: &EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> bool {
    let Some(building) = grid.buildings().get(&slot) else {
        return false;
    };
    if building.repair.is_some() || building.hp >= building.max_hp {
        return false;
    }
    repair_heal_amount(building.max_hp - building.hp, economy.energy(), balance).is_some()
}
