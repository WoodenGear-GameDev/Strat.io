//! Движение базы на Движках (`BaseMove`) и перенос патрульных дронов.
//! Опирается на docs/architecture.md §8: `speed = min(sum(thrust) / max(sum(mass), 1), 155)`.

use crate::building::{BaseGrid, BuildingKind};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneState};

use super::rings;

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

/// Зажимает точку назначения `BaseMove` в достижимую область кольца и арены,
/// чтобы база не упиралась бесконечно в границу карты или внутреннего кольца.
pub fn clamp_base_target(x: f32, y: f32, hq_level: u8, balance: &BalanceConfig) -> (f32, f32) {
    let min_border = rings::min_ring_border(hq_level, balance);
    let min_r = if min_border > 0.0 {
        min_border + balance.world.ring_margin
    } else {
        0.0
    };
    let max_r = (balance.world.map_radius - rings::zone_radius(hq_level, balance)).max(min_r + 1.0);
    let r = x.hypot(y);
    if r < min_r {
        if r > 1e-3 {
            let scale = min_r / r;
            (x * scale, y * scale)
        } else {
            (min_r, 0.0)
        }
    } else if r > max_r {
        let scale = max_r / r;
        (x * scale, y * scale)
    } else {
        (x, y)
    }
}

/// Двигает базу `(x, y)` к точке `(tx, ty)` со скоростью `speed`; возвращает `true`, если цель достигнута.
pub fn step_base_move(
    x: &mut f32,
    y: &mut f32,
    tx: f32,
    ty: f32,
    speed: f32,
    dt_sec: f32,
) -> bool {
    if speed <= 0.0 || dt_sec <= 0.0 {
        return false;
    }

    let dx = tx - *x;
    let dy = ty - *y;
    let dist = dx.hypot(dy);
    if dist <= 2.0 {
        return true;
    }

    let step = (speed * dt_sec).min(dist);
    *x += (dx / dist) * step;
    *y += (dy / dist) * step;
    step >= dist - 1e-3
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
            && d.state == DroneState::Garrison
            && (d.x - old_base_x).hypot(d.y - old_base_y) <= carry_r
        {
            d.x += dx;
            d.y += dy;
        }
    }
}
