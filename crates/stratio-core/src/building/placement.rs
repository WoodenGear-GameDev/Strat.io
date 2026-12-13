//! Правило общего ребра и валидация размещения модулей на сетке базы.
//! Опирается на docs/architecture.md §6:
//! новый модуль должен входить в `open_hexes`, не смешивать `Full` и `Rhombus` в одном гексе
//! и касаться хотя бы одного живого модуля базы по общему ребру (вершинное касание не считается).

use crate::grid::{ALL_RHOMBUSES, AxialCoord, Rhombus};

use super::model::{BaseGrid, BuildingKind, SlotId};

/// Описание одного из 6 внешних рёбер pointy-top гекса:
/// куда нужно шагнуть `(dq, dr)`, чтобы попасть в соседний гекс через это ребро,
/// и какой именно ромб соседнего гекса прилегает к этому ребру с обратной стороны.
#[derive(Clone, Copy)]
struct HexEdge {
    /// Сдвиг по оси `q` к соседнему гексу через это ребро.
    dq: i32,
    /// Сдвиг по оси `r` к соседнему гексу через это ребро.
    dr: i32,
    /// Ромб соседнего гекса, которому принадлежит противоположное ребро `(edge + 3) % 6`.
    opposite_rhombus: Rhombus,
}

/// Статическая таблица 6 внешних рёбер гекса по часовой стрелке (от ребра `v0 → v1` до `v5 → v0`).
///
/// Рёбра разбиты по парам на 3 фиксированных ромба текущего гекса:
/// - `Sector0` владеет рёбрами `0` и `1`;
/// - `Sector1` владеет рёбрами `2` и `3`;
/// - `Sector2` владеет рёбрами `4` и `5`.
const HEX_EDGES: [HexEdge; 6] = [
    // Ребро 0 (право, `v0 → v1`): у соседа `(q + 1, r)` это левое ребро `3` (`Sector1`).
    HexEdge { dq: 1, dr: 0, opposite_rhombus: Rhombus::Sector1 },
    // Ребро 1 (право-низ, `v1 → v2`): у соседа `(q, r + 1)` это лево-верхнее ребро `4` (`Sector2`).
    HexEdge { dq: 0, dr: 1, opposite_rhombus: Rhombus::Sector2 },
    // Ребро 2 (лево-низ, `v2 → v3`): у соседа `(q - 1, r + 1)` это право-верхнее ребро `5` (`Sector2`).
    HexEdge { dq: -1, dr: 1, opposite_rhombus: Rhombus::Sector2 },
    // Ребро 3 (лево, `v3 → v4`): у соседа `(q - 1, r)` это правое ребро `0` (`Sector0`).
    HexEdge { dq: -1, dr: 0, opposite_rhombus: Rhombus::Sector0 },
    // Ребро 4 (лево-верх, `v4 → v5`): у соседа `(q, r - 1)` это право-нижнее ребро `1` (`Sector0`).
    HexEdge { dq: 0, dr: -1, opposite_rhombus: Rhombus::Sector0 },
    // Ребро 5 (право-верх, `v5 → v0`): у соседа `(q + 1, r - 1)` это лево-нижнее ребро `2` (`Sector1`).
    HexEdge { dq: 1, dr: -1, opposite_rhombus: Rhombus::Sector1 },
];

/// Проверяет, можно ли построить модуль `kind` в слот `slot` на базе `grid`.
pub fn can_place(grid: &BaseGrid, slot: SlotId, kind: BuildingKind) -> bool {
    // 1. Ядро нельзя построить вручную; Узел открывается только с Ядра Lv3.
    if kind == BuildingKind::Hq {
        return false;
    }
    if kind == BuildingKind::Node && grid.hq_level() < 3 {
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
    has_adjacent_building(grid, slot)
}

/// Проверяет, что слот не занят и не конфликтует с другим форматом (`Full`/`Rhombus`) в том же гексе.
fn is_slot_free(grid: &BaseGrid, slot: SlotId) -> bool {
    let coord = slot.coord();
    if grid.has_building(SlotId::Full(coord)) {
        return false;
    }

    match slot {
        // Целый модуль требует, чтобы в гексе не стояло ни одного ромба-Генератора.
        SlotId::Full(_) => ALL_RHOMBUSES
            .iter()
            .all(|&rhombus| !grid.has_building(SlotId::Rhombus(coord, rhombus))),
        // Ромб требует лишь, чтобы сам этот сектор был свободен (отсутствие `Full` проверили выше).
        SlotId::Rhombus(_, rhombus) => !grid.has_building(SlotId::Rhombus(coord, rhombus)),
    }
}

/// Проверяет, имеет ли слот хотя бы одно общее ребро с уже стоящим живым модулем базы.
fn has_adjacent_building(grid: &BaseGrid, slot: SlotId) -> bool {
    match slot {
        // Целый гекс касается соседей через все 6 своих внешних рёбер.
        SlotId::Full(coord) => HEX_EDGES
            .iter()
            .any(|&edge| touches_across_edge(grid, coord, edge)),

        // Ромб касается 2 других ромбов внутри своего гекса и 2 соседей через свои 2 внешних ребра.
        SlotId::Rhombus(coord, rhombus) => {
            let touches_inside_hex = ALL_RHOMBUSES
                .iter()
                .any(|&other| other != rhombus && grid.has_building(SlotId::Rhombus(coord, other)));

            if touches_inside_hex {
                return true;
            }

            let first_edge = (rhombus as usize) * 2;
            touches_across_edge(grid, coord, HEX_EDGES[first_edge])
                || touches_across_edge(grid, coord, HEX_EDGES[first_edge + 1])
        }
    }
}

/// Проверяет, стоит ли за ребром `edge` гекса `coord` живой модуль, касающийся этого ребра:
/// либо целый модуль `Full` в соседнем гексе, либо его прилегающий `opposite_rhombus`.
fn touches_across_edge(grid: &BaseGrid, coord: AxialCoord, edge: HexEdge) -> bool {
    let neighbor = AxialCoord {
        q: coord.q + edge.dq,
        r: coord.r + edge.dr,
    };
    grid.has_building(SlotId::Full(neighbor))
        || grid.has_building(SlotId::Rhombus(neighbor, edge.opposite_rhombus))
}
