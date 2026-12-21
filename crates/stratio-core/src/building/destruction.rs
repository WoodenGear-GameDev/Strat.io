//! Удаление модулей, чистый BFS-каскад от Ядра и жизненный цикл руин (`3.0` с).
//! Опирается на docs/architecture.md §6:
//! - чистая `remove_and_collapse` удаляет слот и все модули, отрезанные от Ядра или выпавшие
//!   из `open_hexes` (после потери Узла), не смешивая это с флагами руин или экономикой;
//! - `destroy_building` вызывает `remove_and_collapse` и ставит руины на все снесённые слоты;
//! - `sell` в `actions.rs` вызывает `remove_and_collapse` без руин и начисляет возврат.

use std::collections::{BTreeSet, VecDeque};

use crate::config::BalanceConfig;
use stratio_types::AxialCoord;
use stratio_types::{BuildingKind, SlotId};

use super::model::{BaseGrid, Building};
use super::placement;

/// Вражеское разрушение одного модуля в слоте `slot`.
/// Ставит руины на `ruin_sec` секунд на сам модуль (кроме Ядра) и на все каскадно рухнувшие,
/// и возвращает список каскадно рухнувших `(SlotId, Building)` для наград `0.5x` и ретаргета.
pub(crate) fn destroy_building(
    grid: &mut BaseGrid,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Vec<(SlotId, Building)> {
    let Some((destroyed, collapsed)) = remove_and_collapse(grid, slot, balance) else {
        return Vec::new();
    };

    let ruin_sec = balance.buildings.ruin_sec;
    if destroyed.kind != BuildingKind::Hq {
        grid.ruins_mut().insert(slot, ruin_sec);
    }
    for &(lost_slot, _) in &collapsed {
        grid.ruins_mut().insert(lost_slot, ruin_sec);
    }
    collapsed
}

/// Уменьшает таймеры всех активных руин на `dt_sec` и удаляет истёкшие (`remaining <= 0.0`).
pub(crate) fn step_ruins(grid: &mut BaseGrid, dt_sec: f32) {
    if dt_sec <= 0.0 {
        return;
    }
    grid.ruins_mut().retain(|_, remaining| {
        *remaining -= dt_sec;
        *remaining > 0.0
    });
}

/// Проверяет без мутации `BaseGrid`, не вызовет ли продажа `slot` каскадное обрушение других модулей.
/// Единая проверка для ИИ (`ai/pvp_bot/placement.rs`), исключающая дублирование BFS.
pub fn is_safe_to_sell(grid: &BaseGrid, slot: SlotId) -> bool {
    let Some(building) = grid.buildings().get(&slot) else {
        return false;
    };
    if building.kind == BuildingKind::Hq || building.kind == BuildingKind::Node {
        return false;
    }
    let reachable = find_reachable_from_hq(grid, Some(slot));
    reachable.len() + 1 == grid.buildings().len()
}

/// Чисто удаляет модуль `slot` и все отрезанные / выпавшие из `open_hexes` модули без руин и экономики.
/// Повторяет каскад, если обрушение задело Узел (который дополнительно сжимает `open_hexes`).
pub(super) fn remove_and_collapse(
    grid: &mut BaseGrid,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Option<(Building, Vec<(SlotId, Building)>)> {
    let removed = grid.buildings_mut().remove(&slot)?;
    if removed.kind == BuildingKind::Node {
        grid.rebuild_open_hexes(balance);
    }

    let mut collapsed = Vec::new();
    loop {
        let reachable = find_reachable_from_hq(grid, None);
        let disconnected: Vec<SlotId> = grid
            .buildings()
            .keys()
            .copied()
            .filter(|s| !reachable.contains(s))
            .collect();
        if disconnected.is_empty() {
            break;
        }

        let mut lost_node = false;
        for lost_slot in disconnected {
            if let Some(building) = grid.buildings_mut().remove(&lost_slot) {
                if building.kind == BuildingKind::Node {
                    lost_node = true;
                }
                collapsed.push((lost_slot, building));
            }
        }
        if !lost_node {
            break;
        }
        grid.rebuild_open_hexes(balance);
    }

    Some((removed, collapsed))
}

/// Обход базы в ширину (BFS) от Ядра `(0, 0)` по живым модулям внутри `open_hexes`.
/// Параметр `skip_slot` позволяет проверить связность без мутации сетки (для `is_safe_to_sell`).
fn find_reachable_from_hq(grid: &BaseGrid, skip_slot: Option<SlotId>) -> BTreeSet<SlotId> {
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    let mut visited = BTreeSet::new();

    if skip_slot == Some(hq_slot) || !grid.has_building(hq_slot) {
        return visited;
    }

    let mut queue = VecDeque::new();
    visited.insert(hq_slot);
    queue.push_back(hq_slot);

    while let Some(current) = queue.pop_front() {
        for neighbor in placement::adjacent_live_slots(grid, current) {
            if skip_slot == Some(neighbor) {
                continue;
            }
            // Инвариант `open_hexes`: после потери Узла модули вне открытых гексов обязаны рухнуть,
            // даже если к ним оставалась петля по общим рёбрам.
            if !grid.open_hexes().contains(&neighbor.coord()) {
                continue;
            }
            if visited.insert(neighbor) {
                queue.push_back(neighbor);
            }
        }
    }

    visited
}
