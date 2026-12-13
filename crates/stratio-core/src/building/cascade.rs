//! BFS-каскад обрушения отрезанных модулей базы и жизненный цикл руин (`3.0` с).
//! Опирается на docs/architecture.md §6:
//! - при потере любого модуля запускается обход в ширину (BFS) от Ядра `(0, 0)` по живым соседям;
//! - при вражеском разрушении и сам модуль, и каскадно рухнувшие модули оставляют руины на `3.0` с;
//! - при добровольной продаже каскадно отвалившиеся модули исчезают без возврата и без руин.

use std::collections::{HashSet, VecDeque};

use crate::config::BalanceConfig;
use crate::grid::AxialCoord;

use super::model::{BaseGrid, Building, BuildingKind, SlotId};
use super::placement;

/// Вражеское разрушение одного модуля в слоте `slot`.
///
/// Удаляет целевой модуль, оставляет на его месте руину на `ruin_sec` секунд (кроме Ядра),
/// запускает BFS-каскад от Ядра и возвращает список всех каскадно рухнувших модулей
/// (понадобится в бою для начисления награды `0.5x` за каскад).
pub fn destroy_building(
    grid: &mut BaseGrid,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Vec<Building> {
    let Some(destroyed) = grid.buildings_mut().remove(&slot) else {
        return Vec::new();
    };

    if destroyed.kind != BuildingKind::Hq {
        grid.ruins_mut().insert(slot, balance.buildings.ruin_sec);
    }

    if destroyed.kind == BuildingKind::Node {
        grid.rebuild_open_hexes(balance);
    }

    collapse_disconnected(grid, true, balance)
}

/// Уменьшает таймеры всех активных руин на `dt_sec` и удаляет истёкшие (`remaining <= 0.0`).
pub fn step_ruins(grid: &mut BaseGrid, dt_sec: f32) {
    if dt_sec <= 0.0 {
        return;
    }

    // `retain` проходит по всем записям `HashMap` на месте (аналог `removeWhere` в Dart, только
    // с обратным условием: оставляем элементы, для которых замыкание вернуло `true`).
    grid.ruins_mut().retain(|_, remaining| {
        *remaining -= dt_sec;
        *remaining > 0.0
    });
}

/// Находит все живые модули, потерявшие связь с Ядром `(0, 0)`, и удаляет их каскадом.
///
/// Если `leave_ruins == true` (вражеское разрушение), каждый рухнувший модуль оставляет руину
/// на `balance.buildings.ruin_sec` секунд. Если `false` (добровольная продажа) — исчезает чисто.
pub(super) fn collapse_disconnected(
    grid: &mut BaseGrid,
    leave_ruins: bool,
    balance: &BalanceConfig,
) -> Vec<Building> {
    let reachable = find_reachable_from_hq(grid);

    // Собираем список ключей отдельно, потому что в Rust нельзя одновременно читать `buildings`
    // в цикле и удалять из него элементы.
    let mut disconnected = Vec::new();
    for &slot in grid.buildings().keys() {
        if !reachable.contains(&slot) {
            disconnected.push(slot);
        }
    }

    if disconnected.is_empty() {
        return Vec::new();
    }

    let mut collapsed = Vec::with_capacity(disconnected.len());
    let mut lost_node = false;

    for slot in disconnected {
        if let Some(building) = grid.buildings_mut().remove(&slot) {
            if building.kind == BuildingKind::Node {
                lost_node = true;
            }
            if leave_ruins {
                grid.ruins_mut().insert(slot, balance.buildings.ruin_sec);
            }
            collapsed.push(building);
        }
    }

    if lost_node {
        grid.rebuild_open_hexes(balance);
    }

    collapsed
}

/// Обход базы в ширину (BFS) от Ядра `(0, 0)` по живым модулям через общие рёбра.
/// Руины хранятся в отдельной таблице `ruins`, поэтому автоматически разрывают путь.
fn find_reachable_from_hq(grid: &BaseGrid) -> HashSet<SlotId> {
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    let mut visited = HashSet::new();

    if !grid.has_building(hq_slot) {
        return visited;
    }

    // `VecDeque` — двусторонняя очередь (аналог `Queue` из `dart:collection`):
    // `push_back` кладёт в конец, `pop_front` забирает с начала за O(1).
    let mut queue = VecDeque::new();
    visited.insert(hq_slot);
    queue.push_back(hq_slot);

    while let Some(current) = queue.pop_front() {
        for neighbor in placement::adjacent_live_slots(grid, current) {
            // `HashSet::insert` возвращает `true`, только если элемента ещё не было во множестве.
            if visited.insert(neighbor) {
                queue.push_back(neighbor);
            }
        }
    }

    visited
}
