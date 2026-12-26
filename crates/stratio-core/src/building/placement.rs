//! Правило общего ребра и валидация размещения модулей на сетке базы.
//! Опирается на docs/architecture.md §6:
//! новый модуль должен входить в `open_hexes`, не смешивать `Full` и `Rhombus` в одном гексе
//! и касаться хотя бы одного живого модуля базы по общему ребру (вершинное касание не считается).

use crate::grid::{ALL_RHOMBUSES};
use stratio_types::{AxialCoord, BuildingKind, DroneKind, Rhombus, SlotId, TurretMode};

use super::model::BaseGrid;

/// 6 направлений к соседям pointy-top гекса по часовой стрелке (`v0 → v1` .. `v5 → v0`).
/// Единый источник правды для `building::placement` и контура периметра в `stratio-wasm`.
pub const HEX_EDGE_OFFSETS: [(i32, i32); 6] = [
    (1, 0),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (0, -1),
    (1, -1),
];

/// Противоположный ромб соседнего гекса для каждого из 6 рёбер `HEX_EDGE_OFFSETS` (`(edge + 3) % 6`).
/// Рёбра разбиты по парам: `Sector0` (0, 1), `Sector1` (2, 3), `Sector2` (4, 5).
const OPPOSITE_RHOMBUSES: [Rhombus; 6] = [
    Rhombus::Sector1,
    Rhombus::Sector2,
    Rhombus::Sector2,
    Rhombus::Sector0,
    Rhombus::Sector0,
    Rhombus::Sector1,
];

/// Минимальный уровень Ядра, необходимый для постройки модуля `kind`.
pub fn required_hq_level(kind: BuildingKind) -> u8 {
    match kind {
        BuildingKind::Engine => 2,
        BuildingKind::Node => 3,
        _ => 1,
    }
}

/// Минимальный уровень Казармы для производства дрона `kind` (`1 / 2 / 3`).
pub fn required_barracks_level(kind: DroneKind) -> u8 {
    match kind {
        DroneKind::Raider => 1,
        DroneKind::Shooter => 2,
        DroneKind::Titan => 3,
    }
}

/// Минимальный уровень Турели для включения режима `mode` (`1 / 2 / 3`).
pub fn required_turret_level(mode: TurretMode) -> u8 {
    match mode {
        TurretMode::Autocannon => 1,
        TurretMode::Plasma => 2,
        TurretMode::Siege => 3,
    }
}

/// Проверяет, можно ли построить модуль `kind` в слот `slot` на базе `grid`.
pub fn can_place(grid: &BaseGrid, slot: SlotId, kind: BuildingKind) -> bool {
    // 1. Ядро нельзя построить вручную; остальные модули открываются по уровню Ядра.
    if kind == BuildingKind::Hq {
        return false;
    }
    if grid.hq_level() < required_hq_level(kind) {
        return false;
    }

    // 2. Генератор ставится только в ромб, все остальные модули — только в целый гекс.
    let slot_is_rhombus = matches!(slot, SlotId::Rhombus(_, _));
    if kind.is_rhombus() != slot_is_rhombus {
        return false;
    }

    // 3. Целевой гекс должен входить в открытую строительную зону базы.
    if !grid.open_hexes().contains(&slot.coord()) {
        return false;
    }

    // 4. Слот свободен и не нарушает запрет смешивания `Full` и `Rhombus` в одном гексе.
    if !is_slot_free(grid, slot) {
        return false;
    }

    // 5. Правило общего ребра: касаемся хотя бы одного живого модуля по стороне.
    !adjacent_live_slots(grid, slot).is_empty()
}

/// Возвращает список всех живых модулей базы, касающихся `slot` по общему ребру.
///
/// Используется в двух местах:
/// - в `can_place` — чтобы убедиться, что новый модуль примыкает хотя бы к одному живому модулю;
/// - в `destruction::find_reachable_from_hq` — как рёбра графа для обхода базы в ширину (BFS) от Ядра.
pub fn adjacent_live_slots(grid: &BaseGrid, slot: SlotId) -> Vec<SlotId> {
    let mut neighbors = Vec::new();

    match slot {
        // Целый гекс касается соседей через все 6 своих внешних рёбер.
        SlotId::Full(coord) => {
            for edge_idx in 0..6 {
                push_edge_neighbors(grid, coord, edge_idx, &mut neighbors);
            }
        }

        // Ромб касается 2 других ромбов внутри своего гекса и 2 соседей через свои 2 внешних ребра.
        SlotId::Rhombus(coord, rhombus) => {
            for &other in &ALL_RHOMBUSES {
                if other != rhombus {
                    let inner_slot = SlotId::Rhombus(coord, other);
                    if grid.has_building(inner_slot) {
                        neighbors.push(inner_slot);
                    }
                }
            }

            let first_edge = (rhombus as usize) * 2;
            push_edge_neighbors(grid, coord, first_edge, &mut neighbors);
            push_edge_neighbors(grid, coord, first_edge + 1, &mut neighbors);
        }
    }

    neighbors
}

/// Проверяет, что слот не занят ни живым модулем, ни руиной,
/// и не конфликтует с другим форматом (`Full`/`Rhombus`) в том же гексе.
fn is_slot_free(grid: &BaseGrid, slot: SlotId) -> bool {
    let coord = slot.coord();
    if is_slot_occupied(grid, SlotId::Full(coord)) {
        return false;
    }

    match slot {
        // Целый модуль требует, чтобы в гексе не было ни живых ромбов, ни руин ромбов.
        SlotId::Full(_) => ALL_RHOMBUSES
            .iter()
            .all(|&rhombus| !is_slot_occupied(grid, SlotId::Rhombus(coord, rhombus))),
        // Ромб требует лишь, чтобы сам этот сектор не был занят зданием или руиной.
        SlotId::Rhombus(_, rhombus) => !is_slot_occupied(grid, SlotId::Rhombus(coord, rhombus)),
    }
}

/// Возвращает `true`, если в слоте стоит либо живой модуль, либо руина (оба блокируют стройку).
fn is_slot_occupied(grid: &BaseGrid, slot: SlotId) -> bool {
    grid.has_building(slot) || grid.has_ruin(slot)
}

/// Добавляет в `out` живого соседа за ребром `edge_idx` гекса `coord`, если он есть:
/// либо целый модуль `Full` в соседнем гексе, либо его прилегающий противоположный ромб.
fn push_edge_neighbors(grid: &BaseGrid, coord: AxialCoord, edge_idx: usize, out: &mut Vec<SlotId>) {
    let (dq, dr) = HEX_EDGE_OFFSETS[edge_idx];
    let neighbor = AxialCoord {
        q: coord.q + dq,
        r: coord.r + dr,
    };

    let full_slot = SlotId::Full(neighbor);
    if grid.has_building(full_slot) {
        out.push(full_slot);
    }

    let rhombus_slot = SlotId::Rhombus(neighbor, OPPOSITE_RHOMBUSES[edge_idx]);
    if grid.has_building(rhombus_slot) {
        out.push(rhombus_slot);
    }
}
