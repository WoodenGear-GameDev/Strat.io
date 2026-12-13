//! Модель модулей базы и хранилище занятых слотов на аксиальной сетке.
//! Опирается на docs/architecture.md §6: в одном гексе допустимы либо один целый модуль `Full`,
//! либо до 3 Генераторов в фиксированных ромбах `Rhombus(0..=2)`.

use std::collections::{HashMap, HashSet};

use crate::grid::{self, AxialCoord, Rhombus};

use super::placement;

/// Вид модуля базы (6 типов из docs/architecture.md §6).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildingKind {
    /// Центральное Ядро в `(0, 0)` — ставится автоматически, вручную строить нельзя.
    Hq,
    /// Генератор Энергии — единственный модуль, который занимает один из 3 ромбов гекса.
    Generator,
    /// Защитная Турель — занимает целый гекс.
    Turret,
    /// Казарма («Дроны») — занимает целый гекс.
    Barracks,
    /// Узел расширения зоны базы — занимает целый гекс.
    Node,
    /// Движок — занимает целый гекс.
    Engine,
}

/// Уникальный адрес ячейки на сетке базы: либо целый гекс, либо один из 3 ромбов.
///
/// В Rust варианты `enum` могут нести данные внутри себя (как `sealed class` в Dart 3).
/// Атрибут `Hash` позволяет использовать `SlotId` напрямую как ключ в `HashMap`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlotId {
    /// Целый гекс с координатами `(q, r)`.
    Full(AxialCoord),
    /// Один из 3 фиксированных ромбов внутри гекса `(q, r)`.
    Rhombus(AxialCoord, Rhombus),
}

/// Сетка одной базы: открытые для стройки гексы и живые модули по их слотам.
pub struct BaseGrid {
    /// Все гексы, в которых разрешено строительство (диск Ядра + позже диски Узлов).
    open_hexes: HashSet<AxialCoord>,
    /// Живые модули базы, разложенные по слотам (`Map<SlotId, BuildingKind>` в Dart).
    buildings: HashMap<SlotId, BuildingKind>,
}

impl BuildingKind {
    /// Возвращает `true`, если этот вид модуля строится в секторе-ромбе (только Генератор).
    pub fn is_rhombus(self) -> bool {
        self == Self::Generator
    }
}

impl SlotId {
    /// Возвращает аксиальные координаты гекса, которому принадлежит этот слот.
    pub fn coord(self) -> AxialCoord {
        match self {
            Self::Full(coord) => coord,
            Self::Rhombus(coord, _) => coord,
        }
    }
}

impl BaseGrid {
    /// Создаёт стартовую базу с Ядром Lv1 в `(0, 0)` и открытым диском из 7 гексов.
    pub fn new() -> Self {
        let center = AxialCoord { q: 0, r: 0 };

        let mut open_hexes = HashSet::new();
        grid::insert_hex_disk(center, grid::core_hex_radius(1), &mut open_hexes);

        let mut buildings = HashMap::new();
        buildings.insert(SlotId::Full(center), BuildingKind::Hq);

        Self {
            open_hexes,
            buildings,
        }
    }

    /// Возвращает ссылку на множество всех открытых для стройки гексов базы.
    pub fn open_hexes(&self) -> &HashSet<AxialCoord> {
        &self.open_hexes
    }

    /// Возвращает ссылку на таблицу всех живых модулей базы (`SlotId -> BuildingKind`).
    pub fn buildings(&self) -> &HashMap<SlotId, BuildingKind> {
        &self.buildings
    }

    /// Проверяет, стоит ли живой модуль ровно в указанном слоте.
    pub fn has_building(&self, slot: SlotId) -> bool {
        self.buildings.contains_key(&slot)
    }

    /// Пытается поставить модуль `kind` в слот `slot` по правилам `can_place`.
    /// Возвращает `true`, если модуль поставлен, или `false`, если размещение запрещено.
    pub fn place(&mut self, slot: SlotId, kind: BuildingKind) -> bool {
        if !placement::can_place(self, slot, kind) {
            return false;
        }
        self.buildings.insert(slot, kind);
        true
    }
}
