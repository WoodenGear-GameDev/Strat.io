//! Модель модулей базы и хранилище занятых слотов на аксиальной сетке.
//! Опирается на docs/architecture.md §6: в одном гексе допустимы либо один целый модуль `Full`,
//! либо до 3 Генераторов в фиксированных ромбах `Rhombus(0..=2)`.

use std::collections::{HashMap, HashSet};

use crate::config::BalanceConfig;
use crate::drone::DroneKind;
use crate::grid::{self, AxialCoord, Rhombus};

/// Вид модуля базы (6 типов из docs/architecture.md §6).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildingKind {
    /// Центральное Ядро в `(0, 0)` — ставится автоматически, вручную строить и продавать нельзя.
    Hq,
    /// Генератор Энергии — единственный модуль, который занимает один из 3 ромбов гекса.
    Generator,
    /// Защитная Турель — занимает целый гекс.
    Turret,
    /// Казарма («Дроны») — занимает целый гекс.
    Barracks,
    /// Узел расширения зоны базы — открывается с Ядра Lv3, занимает целый гекс.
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

/// Состояние активного плавного ремонта одного модуля.
#[derive(Clone, Copy)]
pub struct RepairProgress {
    /// Сколько HP ещё осталось восстановить в рамках текущего ремонта.
    pub remaining_hp: f32,
    /// Скорость восстановления HP в секунду (`heal / duration`).
    pub hp_per_sec: f32,
}

/// Один живой модуль базы со здоровьем, уровнем и суммой вложенных ресурсов (для возврата при продаже).
#[derive(Clone, Copy)]
pub struct Building {
    pub kind: BuildingKind,
    /// Текущий уровень модуля (`1`, `2` или `3`).
    pub level: u8,
    pub hp: f32,
    pub max_hp: f32,
    /// Сколько Энергии суммарно вложено в постройку и апгрейды этого модуля.
    pub energy_invested: f32,
    /// Сколько Эссенции суммарно вложено в постройку и апгрейды этого модуля.
    pub essence_invested: f32,
    /// Активный плавный ремонт (`Some(...)`) либо отсутствие ремонта (`None`).
    pub repair: Option<RepairProgress>,
    /// Пауза производства дронов (используется у Казармы).
    pub barracks_paused: bool,
    /// Выбранный тип дрона для спавна (используется у Казармы; по умолчанию Рейдер).
    pub barracks_drone: DroneKind,
    /// Накопленный таймер спавна следующего дрона в секундах (используется у Казармы).
    pub spawn_timer_sec: f32,
    /// Режим Турели: `0` Автопушка (Lv1+), `1` Плазма (Lv2+), `2` Осадная (Lv3).
    pub turret_mode: u8,
    /// Оставшаяся перезарядка выстрела Турели в секундах.
    pub attack_cooldown_sec: f32,
}

/// Сетка одной базы: открытые для стройки гексы, живые модули и временные руины.
pub struct BaseGrid {
    /// Все гексы, в которых разрешено строительство (диск Ядра + диски живых Узлов).
    open_hexes: HashSet<AxialCoord>,
    /// Живые модули базы, разложенные по слотам (`Map<SlotId, Building>` в Dart).
    buildings: HashMap<SlotId, Building>,
    /// Руины модулей, уничтоженных врагом: слот → оставшееся время жизни в секундах (`3.0` с).
    /// Хранятся отдельно от `buildings`, чтобы руина не могла считаться живым модулем ни в экономике, ни в BFS.
    ruins: HashMap<SlotId, f32>,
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
    pub fn new(balance: &BalanceConfig) -> Self {
        let center = AxialCoord { q: 0, r: 0 };
        let hq_lv1 = balance.buildings.level(BuildingKind::Hq, 1);

        let mut buildings = HashMap::new();
        buildings.insert(
            SlotId::Full(center),
            Building {
                kind: BuildingKind::Hq,
                level: 1,
                hp: hq_lv1.hp,
                max_hp: hq_lv1.hp,
                energy_invested: 0.0,
                essence_invested: 0.0,
                repair: None,
                barracks_paused: false,
                barracks_drone: DroneKind::Raider,
                spawn_timer_sec: 0.0,
                turret_mode: 0,
                attack_cooldown_sec: 0.0,
            },
        );

        let mut grid = Self {
            open_hexes: HashSet::new(),
            buildings,
            ruins: HashMap::new(),
        };
        grid.rebuild_open_hexes(balance);
        grid
    }

    /// Возвращает ссылку на множество всех открытых для стройки гексов базы.
    pub fn open_hexes(&self) -> &HashSet<AxialCoord> {
        &self.open_hexes
    }

    /// Возвращает ссылку на таблицу всех живых модулей базы (`SlotId -> Building`).
    pub fn buildings(&self) -> &HashMap<SlotId, Building> {
        &self.buildings
    }

    /// Возвращает изменяемую ссылку на таблицу модулей (для операций в `building/`).
    pub(super) fn buildings_mut(&mut self) -> &mut HashMap<SlotId, Building> {
        &mut self.buildings
    }

    /// Возвращает изменяемую ссылку на конкретный модуль (нужно спавнеру Казарм).
    pub fn building_mut(&mut self, slot: SlotId) -> Option<&mut Building> {
        self.buildings.get_mut(&slot)
    }

    /// Возвращает ссылку на таблицу активных руин (`SlotId -> remaining_sec`).
    pub fn ruins(&self) -> &HashMap<SlotId, f32> {
        &self.ruins
    }

    /// Возвращает изменяемую ссылку на таблицу руин (для каскада и тика таймеров).
    pub(super) fn ruins_mut(&mut self) -> &mut HashMap<SlotId, f32> {
        &mut self.ruins
    }

    /// Проверяет, стоит ли живой модуль ровно в указанном слоте.
    pub fn has_building(&self, slot: SlotId) -> bool {
        self.buildings.contains_key(&slot)
    }

    /// Проверяет, лежит ли руина ровно в указанном слоте.
    pub fn has_ruin(&self, slot: SlotId) -> bool {
        self.ruins.contains_key(&slot)
    }

    /// Возвращает текущий уровень Ядра в `(0, 0)` (`1..=3`).
    pub fn hq_level(&self) -> u8 {
        let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
        self.buildings.get(&hq_slot).map_or(1, |hq| hq.level)
    }

    /// Считает количество живых модулей вида `kind` на базе (нужно для формулы цены `1.45^N`).
    pub fn count_kind(&self, kind: BuildingKind) -> usize {
        self.buildings
            .values()
            .filter(|building| building.kind == kind)
            .count()
    }

    /// Пересчитывает множество открытых гексов: диск Ядра (`core_hex_radius`) + диски всех живых Узлов.
    pub fn rebuild_open_hexes(&mut self, balance: &BalanceConfig) {
        self.open_hexes.clear();
        let center = AxialCoord { q: 0, r: 0 };
        let hq_radius = grid::core_hex_radius(self.hq_level());
        grid::insert_hex_disk(center, hq_radius, &mut self.open_hexes);

        let node_radius = balance.buildings.node_hex_radius;
        for (&slot, building) in &self.buildings {
            if building.kind == BuildingKind::Node {
                grid::insert_hex_disk(slot.coord(), node_radius, &mut self.open_hexes);
            }
        }
    }

    /// Полностью заменяет здания и руины базы данными из авторитетного серверного снапшота
    /// и пересчитывает открытые гексы `open_hexes`.
    pub fn apply_snapshot(
        &mut self,
        buildings: Vec<(SlotId, Building)>,
        ruins: Vec<(SlotId, f32)>,
        balance: &BalanceConfig,
    ) {
        self.buildings.clear();
        for (slot, building) in buildings {
            self.buildings.insert(slot, building);
        }

        self.ruins.clear();
        for (slot, remaining_sec) in ruins {
            self.ruins.insert(slot, remaining_sec);
        }

        self.rebuild_open_hexes(balance);
    }
}
