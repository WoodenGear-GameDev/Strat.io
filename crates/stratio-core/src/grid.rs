//! Правила размещения зданий на гекс-сетке базы (`stratio-core::grid`).
//!
//! Все функции здесь чистые и принимают срез `&[Building]` — поэтому их вызывает
//! и сервер при обработке `ClientMsg::Build`, и клиентский WASM при подсветке
//! зелёного/красного превью под курсором мыши.

use stratio_protocol::{
    BalanceConfig, BuildingKind, HexCoord, Slot, SlotAddr, hex::shares_edge,
};

use crate::state::Building;

/// Причина отказа при попытке поставить здание в слот.
///
/// Используется числовой `enum` вместо строк (`String`/`format!`), чтобы WASM
/// оставался компактным и быстрым.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementError {
    /// Некорректный индекс ромба (`Rhombus(>= 3)`).
    InvalidSlot,
    /// Тип здания не подходит этому слоту (например, Ядро строить нельзя,
    /// а Генератор требует `Slot::Rhombus`, а не `Slot::Full`).
    SlotKindMismatch,
    /// Гекс находится за пределами разрешённого кольца застройки вокруг Ядра
    /// (или это центральный гекс `(0, 0)` самого Ядра).
    OutOfBuildRing,
    /// Слот уже занят другим зданием (или конфликтует с `Slot::Full` в том же гексе).
    Occupied,
    /// Новый слот не имеет ни одного общего ребра с уже существующими зданиями базы.
    NoSharedEdge,
}

/// Проверяет, разрешено ли поставить здание `kind` в слот `addr` на базе с
/// текущим списком зданий `buildings`.
///
/// Проверяются 5 инвариантов по порядку:
/// 1. Валидность индекса ромба (`0..=2`).
/// 2. Соответствие типа здания и типа слота (`Generator` ↔ `Rhombus`).
/// 3. Попадание в разрешённое кольцо застройки вокруг Ядра (`1..=cfg.core.build_rings`).
/// 4. Отсутствие наложений с уже стоящими зданиями в этом гексе.
/// 5. Наличие хотя бы одного **общего ребра** с уже существующим зданием базы.
pub fn check_placement(
    buildings: &[Building],
    kind: BuildingKind,
    addr: SlotAddr,
    cfg: &BalanceConfig,
) -> Result<(), PlacementError> {
    // 1. Защита от подделанных пакетов с `Rhombus(99)`.
    if !addr.slot.is_valid() {
        return Err(PlacementError::InvalidSlot);
    }

    // 2. Ядро нельзя построить вручную, а слот должен совпадать с размером здания.
    if kind == BuildingKind::Core
        || kind.is_full_hex() != matches!(addr.slot, Slot::Full)
    {
        return Err(PlacementError::SlotKindMismatch);
    }

    // 3. Проверяем, что гекс не центральный (0, 0) и лежит внутри кольца застройки Ядра.
    let dist = addr.coord.distance(HexCoord::ORIGIN);
    if dist == 0 || dist > cfg.core.build_rings {
        return Err(PlacementError::OutOfBuildRing);
    }

    // 4. Запрет наложения: `Slot::Full` конфликтует со всем гексом,
    // а два ромба конфликтуют, только если у них одинаковый индекс.
    let occupied = buildings.iter().any(|b| {
        b.addr.coord == addr.coord
            && (b.addr.slot == Slot::Full
                || addr.slot == Slot::Full
                || b.addr.slot == addr.slot)
    });
    if occupied {
        return Err(PlacementError::Occupied);
    }

    // 5. Правило стыковки: у нового слота должно быть общее ребро
    // хотя бы с одним уже построенным зданием базы.
    let touches_edge = buildings.iter().any(|b| shares_edge(addr, b.addr));
    if !touches_edge {
        return Err(PlacementError::NoSharedEdge);
    }

    Ok(())
}
