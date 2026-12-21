//! Общие базовые типы домена и сетевого протокола Stratio (`stratio-types`).
//! Единое определение для `stratio-core`, `stratio-protocol`, `stratio-game`, `stratio-sim`
//! и `stratio-wasm` — без дублей `Net*` и конвертеров между слоями.
//! Зависимости: только `serde` с `derive`, без игровой логики и сериализатора `postcard`.

use serde::{Deserialize, Serialize};

/// Дискретные аксиальные координаты одного гекса на сетке базы (Ядро всегда в `(0, 0)`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct AxialCoord {
    /// Горизонтальная ось сетки (вправо: `+1`, влево: `-1`).
    pub q: i32,
    /// Диагональная ось сетки (вправо-вниз: `+1`, влево-вверх: `-1`).
    pub r: i32,
}

/// Номер фиксированного ромба внутри одного гекса (`0..=2`).
///
/// Явные числовые значения (`= 0`, `= 1`, `= 2`) позволяют безопасно переводить
/// вариант в байт `rhombus as u8` на границе WASM и при этом запрещают
/// существование «четвёртого» ромба на уровне системы типов Rust.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum Rhombus {
    /// Пара треугольников `(0, 1)` — вершины `[центр, v0, v1, v2]`.
    Sector0 = 0,
    /// Пара треугольников `(2, 3)` — вершины `[центр, v2, v3, v4]`.
    Sector1 = 1,
    /// Пара треугольников `(4, 5)` — вершины `[центр, v4, v5, v0]`.
    Sector2 = 2,
}

/// Уникальный адрес ячейки на сетке базы: либо целый гекс, либо один из 3 ромбов.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum SlotId {
    Full(AxialCoord),
    Rhombus(AxialCoord, Rhombus),
}

/// Вид модуля базы (6 типов из docs/architecture.md §6).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum BuildingKind {
    Hq = 0,
    Generator = 1,
    Turret = 2,
    Barracks = 3,
    Node = 4,
    Engine = 5,
}

/// Тип дрона, производимого Казармой (docs/architecture.md §6).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum DroneKind {
    /// Быстрый дешёвый ближний дрон (Казарма Lv1+, `supply = 1`).
    Raider = 0,
    /// Дальнобойный дрон (Казарма Lv2+, `supply = 2`).
    Shooter = 1,
    /// Тяжёлый осадный дрон (Казарма Lv3, `supply = 3`).
    Titan = 2,
}

/// Роль дрона: гарнизон базы или активный отряд.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum DroneRole {
    Garrison,
    Squad,
}

/// Режим стрельбы Турели (переключается мгновенно за `0` с).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum TurretMode {
    Autocannon = 0,
    Plasma = 1,
    Siege = 2,
}

/// Тип оружия для события `hitscan`-выстрела (`0..=2` режимы Турели, `3` Стрелок).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum WeaponType {
    Autocannon = 0,
    Plasma = 1,
    Siege = 2,
    Shooter = 3,
}

/// Вид ресурса для одноразового эффекта частиц, летящих в HUD (`RewardBurst`).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum RewardKind {
    Energy = 0,
    Essence = 1,
}

/// Ссылка на конкретный модуль конкретной базы `(owner_id, slot)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct TargetSlot {
    pub owner_id: u32,
    pub slot: SlotId,
}

/// Ссылка на статичную цель мира (здание, Аттрактор или кристалл).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum StaticTargetRef {
    Building(TargetSlot),
    Attractor(u32),
    Crystal(u32),
}

/// Единая цель приказа базы или отряда дронов: мировая точка или фокус на статичной цели.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum OrderTarget {
    Point { x: f32, y: f32 },
    Focus(StaticTargetRef),
}

impl Rhombus {
    /// Преобразует числовой индекс `0`, `1` или `2` в `Rhombus` (или `None` для неверного числа).
    pub fn from_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(Self::Sector0),
            1 => Some(Self::Sector1),
            2 => Some(Self::Sector2),
            _ => None,
        }
    }
}

impl SlotId {
    /// Возвращает координаты гекса, которому принадлежит слот.
    pub fn coord(self) -> AxialCoord {
        match self {
            Self::Full(coord) => coord,
            Self::Rhombus(coord, _) => coord,
        }
    }
}

impl BuildingKind {
    /// Возвращает `true`, если этот вид модуля строится в секторе-ромбе (только Генератор).
    pub fn is_rhombus(self) -> bool {
        self == Self::Generator
    }

    pub fn to_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Hq),
            1 => Some(Self::Generator),
            2 => Some(Self::Turret),
            3 => Some(Self::Barracks),
            4 => Some(Self::Node),
            5 => Some(Self::Engine),
            _ => None,
        }
    }
}

impl DroneKind {
    pub fn to_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Raider),
            1 => Some(Self::Shooter),
            2 => Some(Self::Titan),
            _ => None,
        }
    }
}

impl TurretMode {
    pub fn to_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Autocannon),
            1 => Some(Self::Plasma),
            2 => Some(Self::Siege),
            _ => None,
        }
    }
}

impl WeaponType {
    pub fn to_u8(self) -> u8 {
        self as u8
    }

    pub fn from_turret_mode(mode: TurretMode) -> Self {
        match mode {
            TurretMode::Autocannon => Self::Autocannon,
            TurretMode::Plasma => Self::Plasma,
            TurretMode::Siege => Self::Siege,
        }
    }

    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Autocannon),
            1 => Some(Self::Plasma),
            2 => Some(Self::Siege),
            3 => Some(Self::Shooter),
            _ => None,
        }
    }
}
