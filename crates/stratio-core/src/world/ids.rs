//! Базовые идентификаторы и перечисления сущностей мира (`docs/architecture.md` §5–6).

use serde::{Deserialize, Serialize};

/// Идентификатор участника матча (живого игрока, PvP-бота или Улья).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParticipantId(pub u32);

/// Идентификатор игровой сущности (здания, дрона или Аттрактора).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EntityId(pub u32);

/// Подслот внутри гекса: целый модуль либо один из 3 фиксированных ромбов `0..=2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HexSlot {
    Full,
    /// Фиксированный ромб Генератора (индекс `0`, `1` или `2`).
    Rhombus(u8),
}

/// Тип модуля базы (6 зданий прототипа).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BuildingKind {
    Hq,
    Generator,
    Turret,
    Barracks,
    Node,
    Engine,
}

/// Тип дрона, производимого Казармой.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DroneKind {
    Raider,
    Archer,
    Titan,
}

/// Настраиваемый режим модуля (для Турели и Казармы).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildingMode {
    /// Режим Турели: `0` Автопушка, `1` Плазма, `2` Осадная.
    TurretMode(u8),
    /// Настройки Казармы: пауза производства и выбранный тип дрона.
    Barracks { paused: bool, drone_kind: DroneKind },
}

/// Единая цель боевого отряда участника.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SquadTarget {
    None,
    Point { x: f32, y: f32 },
    Entity(EntityId),
}
