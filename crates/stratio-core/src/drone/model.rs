//! Модель дронов и цели отряда (`SquadTarget`).
//! Опирается на docs/architecture.md §5–§6: 3 типа дронов (Рейдер, Стрелок, Титан),
//! две роли (гарнизон базы и активный отряд) и строго одна цель отряда на игрока.

use crate::building::SlotId;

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

/// Роль дрона: патрулирует свою базу или летит/кружит у цели отряда `SquadTarget`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DroneRole {
    /// Гарнизон — патрулирует по окружности Вельцля своей базы.
    Garrison,
    /// Активный боевой отряд — следует за `SquadTarget` владельца.
    Squad,
}

/// Единственная цель отряда игрока (в A.5 — либо отсутствует, либо мировая точка).
#[derive(Clone, Copy, PartialEq)]
pub enum SquadTarget {
    /// Внешней цели нет — все дроны должны находиться в гарнизоне.
    None,
    /// Приказ лететь в точку `(x, y)` и встать там на круговую орбиту.
    Point { x: f32, y: f32 },
}

/// Один живой дрон на арене.
#[derive(Clone, Copy)]
pub struct Drone {
    pub id: u32,
    pub owner_id: u32,
    /// Слот Казармы на базе владельца, к которой привязан этот дрон (для локального `supply`).
    pub barracks_slot: SlotId,
    pub kind: DroneKind,
    pub role: DroneRole,
    pub x: f32,
    pub y: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// Пока `true`, дрон летит в точку ручного приказа (до входа в `manual_arrive_radius = 116` px).
    pub en_route_manual: bool,
    /// Текущий угол на орбите патруля или вокруг цели (в радианах).
    pub orbit_angle: f32,
}

impl DroneKind {
    /// Числовой код типа дрона (`0` = Рейдер, `1` = Стрелок, `2` = Титан) для WASM/протокола.
    pub fn to_u8(self) -> u8 {
        match self {
            Self::Raider => 0,
            Self::Shooter => 1,
            Self::Titan => 2,
        }
    }

    /// Восстанавливает `DroneKind` из числового кода (`0..=2`).
    pub fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Raider),
            1 => Some(Self::Shooter),
            2 => Some(Self::Titan),
            _ => None,
        }
    }
}
