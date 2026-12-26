//! Единый калькулятор боевой мощи PvP-бота (без привязки к «я / враг»):
//! сила отдельных дронов/групп и единая оценка «всех зубов» базы (`base_defense_power`).
//! Веса дронов и Турелей вычисляются автоматически из реальных `hp`, `dps` и `range` в `BalanceConfig`
//! (нормировка к Рейдеру = `1.0`), без ручных теневых массивов в `balance/ai.toml`.

use crate::arena;
use crate::config::BalanceConfig;
use stratio_types::{BuildingKind, DroneKind, TurretMode};

use super::perception::{BotView, Point, VisibleDrone};

/// Масштаб бонуса дальнобойности (`1 + range / 300`): учитывает преимущество первого залпа
/// и бесплатного размена на дистанции для Стрелков и Турелей.
const RANGED_POWER_SCALE_PX: f32 = 300.0;

/// Боевая мощь одного дрона `kind`, вычисленная из `balance/drones.toml` (Рейдер = `1.0`).
pub fn drone_power(kind: DroneKind, balance: &BalanceConfig) -> f32 {
    let spec = balance.drones.spec(kind);
    let dps = spec.damage / spec.attack_cooldown_sec.max(0.05);
    raw_combat_power(spec.hp, dps, spec.range) / raider_base_power(balance)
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

/// Боевая мощь одной Турели уровня `level`, вычисленная из `buildings.toml` и `combat.toml`
/// (по базовому режиму `Autocannon`, нормированная к Рейдеру = `1.0`).
pub fn turret_power(level: u8, balance: &BalanceConfig) -> f32 {
    let hp = balance.buildings.level(BuildingKind::Turret, level).hp;
    let stats = balance.combat.turret_level_stats(TurretMode::Autocannon, level);
    let dps = stats.damage * stats.fire_rate;
    raw_combat_power(hp, dps, stats.range) / raider_base_power(balance)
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

/// Интегральная боевая мощь юнита по закону Ланчестера `sqrt(hp * dps)` с бонусом дальности.
fn raw_combat_power(hp: f32, dps: f32, range: f32) -> f32 {
    (hp * dps).max(0.0).sqrt() * (1.0 + range / RANGED_POWER_SCALE_PX)
}

/// Базовая сырая мощь одного Рейдера для нормировки шкалы силы (`Raider = 1.0`).
fn raider_base_power(balance: &BalanceConfig) -> f32 {
    let r = &balance.drones.raider;
    let dps = r.damage / r.attack_cooldown_sec.max(0.05);
    raw_combat_power(r.hp, dps, r.range).max(1.0)
}
