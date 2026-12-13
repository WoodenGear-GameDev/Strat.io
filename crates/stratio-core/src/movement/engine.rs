//! Движение базы на Движках, авто-подлёт при фокусе и перенос патрульных дронов.
//! Опирается на docs/architecture.md §8: `speed = min(sum(thrust) / max(sum(mass), 1), 155)`.

use crate::building::{BaseGrid, BuildingKind};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneRole};

/// Считает максимальную скорость перемещения базы на её живых Движках (`px/с`).
pub fn base_move_speed(grid: &BaseGrid, balance: &BalanceConfig) -> f32 {
    let mut total_thrust = 0.0_f32;
    let mut total_mass = 0.0_f32;

    for b in grid.buildings().values() {
        let spec = balance.buildings.level(b.kind, b.level);
        total_mass += spec.mass;
        if b.kind == BuildingKind::Engine {
            total_thrust += spec.thrust;
        }
    }

    if total_thrust <= 0.0 {
        return 0.0;
    }
    (total_thrust / total_mass.max(1.0)).min(balance.world.max_base_speed)
}

/// Возвращает максимальную дальность стрельбы среди живых Турелей базы (для авто-подлёта при фокусе).
pub fn max_turret_range(grid: &BaseGrid, balance: &BalanceConfig) -> f32 {
    let mut best = 0.0_f32;
    for b in grid.buildings().values() {
        if b.kind == BuildingKind::Turret {
            let stats = balance.combat.turret_level_stats(b.turret_mode, b.level);
            best = best.max(stats.range);
        }
    }
    best
}

/// Двигает базу `(x, y)` к цели `(tx, ty)` со скоростью `speed`, останавливаясь на дистанции `stop_dist`.
/// Возвращает `((dx, dy), reached)` — фактический сдвиг базы и флаг достижения цели.
pub fn step_base_move(
    x: &mut f32,
    y: &mut f32,
    tx: f32,
    ty: f32,
    stop_dist: f32,
    speed: f32,
    dt_sec: f32,
) -> ((f32, f32), bool) {
    if speed <= 0.0 || dt_sec <= 0.0 {
        return ((0.0, 0.0), false);
    }

    let dx = tx - *x;
    let dy = ty - *y;
    let dist = dx.hypot(dy);
    let remaining = dist - stop_dist;
    if remaining <= 2.0 {
        return ((0.0, 0.0), true);
    }

    let step = (speed * dt_sec).min(remaining);
    let mv_x = (dx / dist) * step;
    let mv_y = (dy / dist) * step;
    *x += mv_x;
    *y += mv_y;
    ((mv_x, mv_y), step >= remaining - 1e-3)
}

/// Переносит патрульных дронов вместе с движущейся базой в радиусе `zr + 120` (docs/architecture.md §8).
pub fn carry_patrol_drones(
    owner_id: u32,
    old_base_x: f32,
    old_base_y: f32,
    dx: f32,
    dy: f32,
    zone_r: f32,
    drones: &mut [Drone],
) {
    if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
        return;
    }
    let carry_r = zone_r + 120.0;
    for d in drones {
        if d.owner_id == owner_id
            && d.role == DroneRole::Garrison
            && (d.x - old_base_x).hypot(d.y - old_base_y) <= carry_r
        {
            d.x += dx;
            d.y += dy;
        }
    }
}
