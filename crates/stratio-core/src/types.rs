//! Общий словарь базовых Copy-ключей, идентификаторов и ошибок ядра (`stratio-core`).
//! Опирается на docs/architecture.md §2, §5–§6.
//!
//! Жёсткий инвариант файла: только лёгкие `Copy`-типы без изменяемого состояния и игровой логики.
//! Зависит строго от `grid`, разрывая циклы между `config`, `building`, `drone`, `movement` и `combat`.

use crate::grid::{AxialCoord, Rhombus};

/// Причина отказа действия игрока над модулями, приказами или телепортом.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionError {
    /// Неверный слот, скрытая цель, точка вне обзора/клиренса или модуль не поддерживает действие.
    InvalidSlot,
    /// Не хватает Энергии или Эссенции.
    NotEnoughResources,
}

/// Тип участника в игровой комнате: живой игрок или PvP-бот.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    Human,
    Bot,
}

/// Вид модуля базы (6 типов из docs/architecture.md §6).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildingKind {
    Hq = 0,
    Generator = 1,
    Turret = 2,
    Barracks = 3,
    Node = 4,
    Engine = 5,
}

/// Режим стрельбы Турели (переключается мгновенно за `0` с).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TurretMode {
    Autocannon = 0,
    Plasma = 1,
    Siege = 2,
}

/// Тип дрона, производимого Казармой (docs/architecture.md §6).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DroneKind {
    /// Быстрый дешёвый ближний дрон (Казарма Lv1+, `supply = 1`).
    Raider = 0,
    /// Дальнобойный дрон (Казарма Lv2+, `supply = 2`).
    Shooter = 1,
    /// Тяжёлый осадный дрон (Казарма Lv3, `supply = 3`).
    Titan = 2,
}

/// Уникальный адрес ячейки на сетке базы: либо целый гекс, либо один из 3 ромбов.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlotId {
    Full(AxialCoord),
    Rhombus(AxialCoord, Rhombus),
}

/// Ссылка на конкретный модуль конкретной базы `(owner_id, slot)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetSlot {
    pub owner_id: u32,
    pub slot: SlotId,
}

/// Ссылка на статичную цель мира (здание, Аттрактор или кристалл).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum StaticTargetRef {
    Building(TargetSlot),
    Attractor(u32),
    Crystal(u32),
}

/// Единая цель приказа базы или отряда дронов: мировая точка или фокус на статичной цели.
#[derive(Clone, Copy, PartialEq)]
pub enum OrderTarget {
    Point { x: f32, y: f32 },
    Focus(StaticTargetRef),
}

/// Тип оружия для события `hitscan`-выстрела (`0..=2` режимы Турели, `3` Стрелок).
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WeaponType {
    Autocannon = 0,
    Plasma = 1,
    Siege = 2,
    Shooter = 3,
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

impl SlotId {
    /// Возвращает координаты гекса, которому принадлежит слот.
    pub fn coord(self) -> AxialCoord {
        match self {
            Self::Full(coord) => coord,
            Self::Rhombus(coord, _) => coord,
        }
    }
}
