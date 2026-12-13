//! Операции жизненного цикла модулей: стройка, апгрейд, продажа и плавный ремонт.
//! Опирается на docs/architecture.md §6: лимит уровня `min(hq_lvl + 1, 3)`, Узел с Ядра Lv3,
//! возврат `75%/50%` пропорционально `hp / max_hp` и ремонт `0.35` Энергии/HP.

use crate::config::BalanceConfig;
use crate::drone::DroneKind;
use crate::economy::{self, EconomyState};

use super::cascade;
use super::model::{BaseGrid, Building, BuildingKind, RepairProgress, SlotId};
use super::placement;

/// Строит новый модуль Lv1 в слот `slot`, списывая стоимость (включая `1.45^N` для Узлов и Движков).
/// Возвращает `true`, если модуль построен.
pub fn build(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    kind: BuildingKind,
    balance: &BalanceConfig,
) -> bool {
    if !placement::can_place(grid, slot, kind) {
        return false;
    }

    let cost = economy::build_cost(grid, kind, balance);
    if !economy.spend(cost) {
        return false;
    }

    let lv1 = balance.buildings.level(kind, 1);
    grid.buildings_mut().insert(
        slot,
        Building {
            kind,
            level: 1,
            hp: lv1.hp,
            max_hp: lv1.hp,
            energy_invested: cost.energy,
            essence_invested: cost.essence,
            repair: None,
            barracks_paused: false,
            barracks_drone: DroneKind::Raider,
            spawn_timer_sec: 0.0,
            turret_mode: 0,
            attack_cooldown_sec: 0.0,
        },
    );

    if kind == BuildingKind::Node {
        grid.rebuild_open_hexes(balance);
    }
    true
}

/// Проверяет, доступен ли апгрейд модуля в слоте `slot` по правилам уровней (`min(hq_lvl + 1, 3)`).
pub fn can_upgrade(grid: &BaseGrid, slot: SlotId) -> bool {
    let Some(building) = grid.buildings().get(&slot) else {
        return false;
    };
    building.level < max_allowed_level(building.kind, grid.hq_level())
}

/// Улучшает модуль в слоте `slot` на `+1` уровень, если хватает ресурсов и соблюдён лимит уровня.
/// Прибавляет к текущему `hp` разницу `new_max_hp - old_max_hp`; при апе Ядра расширяет `open_hexes`.
pub fn upgrade(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> bool {
    if !can_upgrade(grid, slot) {
        return false;
    }

    let (kind, next_level) = {
        let building = &grid.buildings()[&slot];
        (building.kind, building.level + 1)
    };

    let cost = economy::upgrade_cost(kind, next_level, balance);
    if !economy.spend(cost) {
        return false;
    }

    let next_spec = balance.buildings.level(kind, next_level);
    // `get_mut` даёт изменяемую ссылку на структуру прямо внутри `HashMap`, без извлечения.
    if let Some(building) = grid.buildings_mut().get_mut(&slot) {
        let hp_gain = (next_spec.hp - building.max_hp).max(0.0);
        building.level = next_level;
        building.max_hp = next_spec.hp;
        building.hp = (building.hp + hp_gain).min(next_spec.hp);
        building.energy_invested += cost.energy;
        building.essence_invested += cost.essence;
    }

    if kind == BuildingKind::Hq {
        grid.rebuild_open_hexes(balance);
    }
    true
}

/// Добровольно продаёт модуль в слоте `slot` (Ядро продать нельзя).
/// Возвращает `75%` вложенной Энергии (до потолка `energy_cap`) и `50%` вложенной Эссенции
/// пропорционально целостности `hp / max_hp`.
pub fn sell(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> bool {
    let Some(building) = grid.buildings().get(&slot) else {
        return false;
    };
    if building.kind == BuildingKind::Hq {
        return false;
    }

    // `remove` вынимает модуль из `HashMap` и возвращает `Option<Building>`.
    let Some(removed) = grid.buildings_mut().remove(&slot) else {
        return false;
    };

    if removed.kind == BuildingKind::Node {
        grid.rebuild_open_hexes(balance);
    }

    // При добровольной продаже отрезанные модули рушатся каскадом без возврата и без руин.
    // Запускаем каскад ДО начисления возврата, чтобы `energy_cap` уже учитывал отвалившиеся Генераторы.
    cascade::collapse_disconnected(grid, false, balance);

    let hp_ratio = (removed.hp / removed.max_hp).clamp(0.0, 1.0);
    let energy_refund = removed.energy_invested * balance.economy.sell_refund_ratio * hp_ratio;
    let essence_refund =
        removed.essence_invested * balance.economy.essence_sell_refund_ratio * hp_ratio;

    economy.add_energy(energy_refund, grid, balance);
    economy.essence += essence_refund;
    true
}

/// Запускает плавный ремонт повреждённого модуля в слоте `slot`.
///
/// Если Энергии не хватает на полный ремонт, чинит частично на весь доступный остаток Энергии.
/// Длительность: `clamp((heal / max_hp) * 10.0, 0.6, 10.0)` секунд.
pub fn start_repair(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> bool {
    let Some(building) = grid.buildings_mut().get_mut(&slot) else {
        return false;
    };
    if building.repair.is_some() || building.hp >= building.max_hp {
        return false;
    }

    let missing_hp = building.max_hp - building.hp;
    let energy_per_hp = balance.economy.repair_energy_per_hp;
    let max_heal_by_energy = economy.energy / energy_per_hp;
    let heal = missing_hp.min(max_heal_by_energy);
    if heal <= 0.0 {
        return false;
    }

    economy.energy = (economy.energy - heal * energy_per_hp).max(0.0);
    let duration = ((heal / building.max_hp) * balance.economy.repair_full_duration_sec).clamp(
        balance.economy.repair_min_duration_sec,
        balance.economy.repair_full_duration_sec,
    );

    building.repair = Some(RepairProgress {
        remaining_hp: heal,
        hp_per_sec: heal / duration,
    });
    true
}

/// Продвигает плавный ремонт всех чинящихся модулей базы на шаг `dt_sec`.
pub fn step_repairs(grid: &mut BaseGrid, dt_sec: f32) {
    if dt_sec <= 0.0 {
        return;
    }

    for building in grid.buildings_mut().values_mut() {
        let Some(mut progress) = building.repair else {
            continue;
        };

        let delta_hp = (progress.hp_per_sec * dt_sec).min(progress.remaining_hp);
        building.hp = (building.hp + delta_hp).min(building.max_hp);
        progress.remaining_hp -= delta_hp;

        if progress.remaining_hp <= 1e-3 || building.hp >= building.max_hp {
            building.repair = None;
        } else {
            building.repair = Some(progress);
        }
    }
}

/// Меняет настройки Казармы в слоте `slot`: паузу и производимый тип дрона.
/// Возвращает `false`, если в слоте нет Казармы или её уровень ниже требуемого для типа дрона.
pub fn set_barracks_mode(
    grid: &mut BaseGrid,
    slot: SlotId,
    paused: bool,
    drone_kind: DroneKind,
    balance: &BalanceConfig,
) -> bool {
    let Some(building) = grid.buildings_mut().get_mut(&slot) else {
        return false;
    };
    if building.kind != BuildingKind::Barracks {
        return false;
    }
    let min_level = balance.drones.spec(drone_kind).min_barracks_level;
    if building.level < min_level {
        return false;
    }
    building.barracks_paused = paused;
    if building.barracks_drone != drone_kind {
        building.barracks_drone = drone_kind;
        building.spawn_timer_sec = 0.0;
    }
    true
}

/// Мгновенно переключает режим Турели (`0` Автопушка, `1` Плазма Lv2+, `2` Осадная Lv3; `0` с).
pub fn set_turret_mode(
    grid: &mut BaseGrid,
    slot: SlotId,
    mode: u8,
    balance: &BalanceConfig,
) -> bool {
    if mode > 2 {
        return false;
    }
    let Some(building) = grid.buildings_mut().get_mut(&slot) else {
        return false;
    };
    if building.kind != BuildingKind::Turret {
        return false;
    }
    let min_level = balance.combat.turret_mode(mode).min_level;
    if building.level < min_level {
        return false;
    }
    building.turret_mode = mode;
    true
}

/// Максимальный допустимый уровень модуля: `3` для Ядра, `min(hq_lvl + 1, 3)` для остальных модулей.
fn max_allowed_level(kind: BuildingKind, hq_level: u8) -> u8 {
    match kind {
        BuildingKind::Hq => 3,
        _ => (hq_level + 1).min(3),
    }
}
