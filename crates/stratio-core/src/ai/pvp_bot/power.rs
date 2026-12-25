//! Единый калькулятор боевой мощи PvP-бота (без привязки к «я / враг»):
//! сила отдельных дронов/групп и единая оценка «всех зубов» базы (`base_defense_power`).

use crate::arena;
use crate::config::BalanceConfig;
use stratio_types::DroneKind;

use super::perception::{BotView, Point, VisibleDrone};

/// Вес боевой мощи одного дрона из `balance/ai.toml` (`[missions].drone_power`).
pub fn drone_power(kind: DroneKind, balance: &BalanceConfig) -> f32 {
    let p = balance.ai.missions.drone_power;
    match kind {
        DroneKind::Raider => p[0],
        DroneKind::Shooter => p[1],
        DroneKind::Titan => p[2],
    }
}

/// Суммарная боевая мощь списка дронов.
pub fn drones_power(drones: &[VisibleDrone], balance: &BalanceConfig) -> f32 {
    drones.iter().map(|d| drone_power(d.kind, balance)).sum()
}

/// Суммарная боевая мощь дронов из `drones`, находящихся в радиусе `radius` от точки `center`.
pub fn drones_power_near(
    drones: &[VisibleDrone],
    center: Point,
    radius: f32,
    balance: &BalanceConfig,
) -> f32 {
    drones
        .iter()
        .filter(|d| (d.pos.x - center.x).hypot(d.pos.y - center.y) <= radius)
        .map(|d| drone_power(d.kind, balance))
        .sum()
}

/// Вес боевой мощи одной Турели уровня `level` из `balance/ai.toml` (`[missions].turret_power`).
pub fn turret_power(level: u8, balance: &BalanceConfig) -> f32 {
    let p = balance.ai.missions.turret_power;
    let idx = (level.saturating_sub(1) as usize).min(p.len() - 1);
    p[idx]
}

/// Единая оценка «всех зубов» любой базы (турели + защитные дроны рядом + базовый вес Ядра).
pub fn base_defense_power(turret_sum: f32, nearby_drone_power: f32, hq_level: u8) -> f32 {
    turret_sum + nearby_drone_power + (hq_level as f32) * 2.0
}

/// Оценка «всех зубов» собственной базы бота по той же формуле `base_defense_power`,
/// что и для чужих баз в `perception.rs`.
pub fn my_base_defense(view: &BotView<'_>, balance: &BalanceConfig) -> f32 {
    let base = view.me;
    let hq_lv = base.grid.hq_level();
    let turret_sum: f32 = base
        .grid
        .buildings()
        .values()
        .filter(|b| b.turret_mode().is_some())
        .map(|b| turret_power(b.level, balance))
        .sum();
    let def_r = arena::zone_radius(hq_lv, balance) + balance.ai.missions.defense_scan_extra_px;
    let my_pos = Point {
        x: base.x,
        y: base.y,
    };
    let nearby_drones = drones_power_near(&view.my_drones, my_pos, def_r, balance);
    base_defense_power(turret_sum, nearby_drones, hq_lv)
}
