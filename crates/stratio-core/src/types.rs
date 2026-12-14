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

/// Тип участника в игровой комнате: живой игрок, PvP-бот или системная база Улья.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParticipantKind {
    Human,
    Bot,
    Hive,
}

/// Вид модуля базы (6 типов из docs/architecture.md §6).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildingKind {
    Hq,
    Generator,
    Turret,
    Barracks,
    Node,
    Engine,
}

/// Режим стрельбы Турели (переключается мгновенно за `0` с).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TurretMode {
    Autocannon,
    Plasma,
    Siege,
}

/// Тип дрона, производимого Казармой (docs/architecture.md §6).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DroneKind {
    /// Быстрый дешёвый ближний дрон (Казарма Lv1+, `supply = 1`).
    Raider,
    /// Дальнобойный дрон (Казарма Lv2+, `supply = 2`).
    Shooter,
    /// Тяжёлый осадный дрон (Казарма Lv3, `supply = 3`).
    Titan,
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

impl BuildingKind {
    /// Возвращает `true`, если этот вид модуля строится в секторе-ромбе (только Генератор).
    pub fn is_rhombus(self) -> bool {
        self == Self::Generator
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Hq => 0,
            Self::Generator => 1,
            Self::Turret => 2,
            Self::Barracks => 3,
            Self::Node => 4,
            Self::Engine => 5,
        }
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
        match self {
            Self::Autocannon => 0,
            Self::Plasma => 1,
            Self::Siege => 2,
        }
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
        match self {
            Self::Raider => 0,
            Self::Shooter => 1,
            Self::Titan => 2,
        }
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
