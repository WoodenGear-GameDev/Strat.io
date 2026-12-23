//! Политики выбора целей для турелей и дронов (`docs/architecture.md` §6, §8).
//! Единая точка правды для кластерного таргета Плазмы, осадного приоритета и весов тяжёлых дронов.

use stratio_types::{DroneKind, TurretMode};

/// Бонусы приоритета (вычитаются из дистанции в пикселях) при выборе вражеского дрона.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HeavyWeights {
    pub shooter_bonus: f32,
    pub titan_bonus: f32,
}

impl HeavyWeights {
    /// Возвращает бонус приоритета для конкретного типа дрона-цели.
    pub(crate) fn bonus_for(self, kind: DroneKind) -> f32 {
        match kind {
            DroneKind::Raider => 0.0,
            DroneKind::Shooter => self.shooter_bonus,
            DroneKind::Titan => self.titan_bonus,
        }
    }
}

/// Единая политика приоритета целей для `hitscan` и наведения дронов.
#[derive(Clone, Copy, Debug)]
pub(crate) enum TargetPolicy {
    /// Ближайшая цель по расстоянию.
    Nearest,
    /// Предпочитает тяжёлых дронов, вычитая `HeavyWeights` из дистанции.
    PreferHeavy(HeavyWeights),
    /// Ищет вражеского дрона с наибольшим числом соседей в `splash_radius`.
    Cluster { splash_radius: f32 },
    /// Ставит вражеские здания и маяки выше дронов, а среди дронов предпочитает тяжёлых.
    BuildingsFirst(HeavyWeights),
}

impl TargetPolicy {
    /// Политика автовыбора цели для указанного режима турели.
    pub(crate) fn for_turret(mode: TurretMode, splash_radius: f32) -> Self {
        match mode {
            TurretMode::Autocannon => Self::Nearest,
            TurretMode::Plasma => Self::Cluster { splash_radius },
            TurretMode::Siege => Self::BuildingsFirst(HeavyWeights {
                shooter_bonus: 200.0,
                titan_bonus: 400.0,
            }),
        }
    }

    /// Политика автовыбора цели для указанного типа дрона.
    pub(crate) fn for_drone(kind: DroneKind) -> Self {
        match kind {
            DroneKind::Raider => Self::Nearest,
            DroneKind::Shooter => Self::PreferHeavy(HeavyWeights {
                shooter_bonus: 110.0,
                titan_bonus: 200.0,
            }),
            DroneKind::Titan => Self::PreferHeavy(HeavyWeights {
                shooter_bonus: 55.0,
                titan_bonus: 105.0,
            }),
        }
    }

    /// Возвращает бонус приоритета по типу вражеского дрона (вычитается из дистанции).
    pub(crate) fn drone_bonus(self, target_kind: DroneKind) -> f32 {
        match self {
            Self::PreferHeavy(weights) | Self::BuildingsFirst(weights) => {
                weights.bonus_for(target_kind)
            }
            Self::Nearest | Self::Cluster { .. } => 0.0,
        }
    }

    /// Истина, если политика сначала ищет вражеские здания и маяки (Аттракторы).
    pub(crate) fn prefers_buildings_first(self) -> bool {
        matches!(self, Self::BuildingsFirst(_))
    }
}
