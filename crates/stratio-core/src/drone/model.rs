//! Модель дронов, конечный автомат `DroneState` и приказ отряда (`SquadOrder`).
//! Опирается на docs/architecture.md §5–§6: 3 типа дронов (Рейдер, Стрелок, Титан),
//! единый автомат состояния дрона и строго одна цель отряда на игрока.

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

/// Явный конечный автомат поведения дрона (заменяет пару `DroneRole + en_route_manual`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DroneState {
    /// Гарнизон — патрулирует по окружности Вельцля своей базы и реагирует на тревогу.
    Garrison,
    /// Активный отряд в перелёте по полярной дуге к цели до входа в радиус прибытия.
    SquadTransit,
    /// Активный отряд в зоне цели — кружит по орбите и ведёт бой.
    SquadOrbit,
}

/// Цель активного приказа отряда: точка арены или конкретный вражеский модуль.
#[derive(Clone, Copy, PartialEq)]
pub enum SquadTarget {
    /// Приказ лететь в точку `(x, y)` и встать там на круговую орбиту.
    Point { x: f32, y: f32 },
    /// Приказ атаковать конкретный вражеский модуль (деградирует в `Point` при гибели/тумане).
    Entity {
        target_player_id: u32,
        slot: SlotId,
        last_x: f32,
        last_y: f32,
    },
}

/// Приказ отряда владельца: либо отсутствует, либо активен с флагом `had_drones`
/// (чтобы пустой гарнизон не стирал свежевыданный приказ на первом же тике).
#[derive(Clone, Copy, PartialEq)]
pub enum SquadOrder {
    None,
    Active {
        target: SquadTarget,
        had_drones: bool,
    },
}

/// Один живой дрон на арене.
#[derive(Clone, Copy)]
pub struct Drone {
    pub id: u32,
    pub owner_id: u32,
    /// Слот Казармы на базе владельца, к которой привязан этот дрон (для локального `supply`).
    pub barracks_slot: SlotId,
    pub kind: DroneKind,
    pub state: DroneState,
    pub x: f32,
    pub y: f32,
    /// Вектор затухающей отдачи после контактного удара или отталкивания от щита (px/с).
    pub recoil_vx: f32,
    pub recoil_vy: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// Оставшаяся перезарядка атаки дрона в секундах.
    pub attack_cooldown_sec: f32,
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

impl DroneState {
    /// Возвращает `true`, если дрон числится в активном боевом отряде (в полёте или на орбите).
    pub fn is_squad(self) -> bool {
        !matches!(self, Self::Garrison)
    }
}

impl SquadOrder {
    /// Возвращает `true`, если у игрока задан активный приказ отряда.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Active { .. })
    }

    /// Возвращает текущую цель отряда, если приказ активен.
    pub fn target(self) -> Option<SquadTarget> {
        match self {
            Self::None => None,
            Self::Active { target, .. } => Some(target),
        }
    }

    /// Возвращает координаты цели для сетевого снапшота (или `None`, если приказа нет).
    pub fn snapshot_xy(self) -> Option<(f32, f32)> {
        match self.target()? {
            SquadTarget::Point { x, y } => Some((x, y)),
            SquadTarget::Entity { last_x, last_y, .. } => Some((last_x, last_y)),
        }
    }
}
