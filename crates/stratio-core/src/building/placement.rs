//! Правило общего ребра и валидация размещения модулей на сетке базы.
//! Опирается на docs/architecture.md §6:
//! новый модуль должен входить в `open_hexes`, не смешивать `Full` и `Rhombus` в одном гексе
//! и касаться хотя бы одного живого модуля базы по общему ребру (вершинное касание не считается).

use crate::grid::{ALL_RHOMBUSES, AxialCoord, Rhombus};
use crate::types::{BuildingKind, SlotId};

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
    !adjacent_live_slots(grid, slot).is_empty()
}

/// Возвращает список всех живых модулей базы, касающихся `slot` по общему ребру.
///
/// Используется в двух местах:
/// - в `can_place` — чтобы убедиться, что новый модуль примыкает хотя бы к одному живому модулю;
/// - в `cascade::collapse_disconnected` — как рёбра графа для обхода базы в ширину (BFS) от Ядра.
pub fn adjacent_live_slots(grid: &BaseGrid, slot: SlotId) -> Vec<SlotId> {
    let mut neighbors = Vec::new();

    match slot {
        // Целый гекс касается соседей через все 6 своих внешних рёбер.
        SlotId::Full(coord) => {
            for &edge in &HEX_EDGES {
                push_edge_neighbors(grid, coord, edge, &mut neighbors);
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
            push_edge_neighbors(grid, coord, HEX_EDGES[first_edge], &mut neighbors);
            push_edge_neighbors(grid, coord, HEX_EDGES[first_edge + 1], &mut neighbors);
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

/// Добавляет в `out` живого соседа за ребром `edge` гекса `coord`, если он есть:
/// либо целый модуль `Full` в соседнем гексе, либо его прилегающий `opposite_rhombus`.
fn push_edge_neighbors(grid: &BaseGrid, coord: AxialCoord, edge: HexEdge, out: &mut Vec<SlotId>) {
    let neighbor = AxialCoord {
        q: coord.q + edge.dq,
        r: coord.r + edge.dr,
    };

    let full_slot = SlotId::Full(neighbor);
    if grid.has_building(full_slot) {
        out.push(full_slot);
    }

    let rhombus_slot = SlotId::Rhombus(neighbor, edge.opposite_rhombus);
    if grid.has_building(rhombus_slot) {
        out.push(rhombus_slot);
    }
}
