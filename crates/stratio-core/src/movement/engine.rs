//! Движение базы на Движках (`BaseMotion`, `BaseMove`), гравитация колец и перенос патрульных дронов.
//! Опирается на docs/architecture.md §4, §7 и §8: `speed = min(sum(thrust) / max(sum(mass), 1), 155)`.

use std::collections::BTreeMap;

use crate::building::{BaseGrid, BuildingKind};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneState};
use crate::world::PlayerBase;

use super::{push, rings, teleport};

/// Конечный автомат движения базы (исключает конфликт `BaseMove` во время зарядки телепорта).
#[derive(Clone, Copy, PartialEq)]
pub enum BaseMotion {
    Idle,
    MoveTo {
        x: f32,
        y: f32,
    },
    Teleporting {
        target_x: f32,
        target_y: f32,
        remaining_sec: f32,
    },
}

/// Задаёт точку движения базы на Движках (`BaseMove`), игнорируется во время зарядки телепорта
/// и зажимается в допустимую область кольца/арены.
pub fn set_base_move(base: &mut PlayerBase, x: f32, y: f32, balance: &BalanceConfig) {
    if matches!(base.motion, BaseMotion::Teleporting { .. }) {
        return;
    }
    let (cx, cy) = clamp_base_target(x, y, base.grid.hq_level(), balance);
    base.motion = BaseMotion::MoveTo { x: cx, y: cy };
}

/// Двигает все базы комнаты (Движки, гравитация 3 колец, Гиперпрыжок, мягкое скольжение дисками).
pub fn step_base_movements(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let ids: Vec<u32> = bases.keys().copied().collect();

    // 1. Автомат движения базы (`Teleporting` / `MoveTo` / `Idle`) и гравитация колец.
    for id in ids {
        let Some(base) = bases.get_mut(&id) else {
            continue;
        };
        let old_x = base.x;
        let old_y = base.y;
        let hq_level = base.grid.hq_level();
        let zr = rings::zone_radius(hq_level, balance);

        match base.motion {
            BaseMotion::Teleporting {
                target_x,
                target_y,
                remaining_sec,
            } => {
                teleport::pull_patrol_for_teleport(id, base.x, base.y, drones, dt_sec, balance);
                let next_sec = remaining_sec - dt_sec;
                if next_sec <= 0.0 {
                    let dx = target_x - base.x;
                    let dy = target_y - base.y;
                    base.x = target_x;
                    base.y = target_y;
                    base.motion = BaseMotion::Idle;
                    base.combat.manual_focus = None;
                    carry_patrol_drones(id, old_x, old_y, dx, dy, zr, drones);
                } else {
                    base.motion = BaseMotion::Teleporting {
                        target_x,
                        target_y,
                        remaining_sec: next_sec,
                    };
                }
                continue;
            }
            BaseMotion::MoveTo { x: tx, y: ty } => {
                let speed = base_move_speed(&base.grid, balance);
                if speed <= 0.0
                    || step_base_move(&mut base.x, &mut base.y, tx, ty, speed, dt_sec)
                {
                    base.motion = BaseMotion::Idle;
                }
            }
            BaseMotion::Idle => {}
        }

        // Системный Улей имеет Ядро Lv2, но стоит в Кольце 1 — гравитация колец на него не действует.
        if !base.is_hive() {
            rings::step_mass_gravity(&mut base.x, &mut base.y, hq_level, dt_sec, balance);
        }

        let total_dx = base.x - old_x;
        let total_dy = base.y - old_y;
        carry_patrol_drones(id, old_x, old_y, total_dx, total_dy, zr, drones);
    }

    // 2. Мягкое выталкивание пересекающихся баз по дискам Ядра (`40`) и Узлов (`50`).
    let mut all_disks: Vec<push::BaseDisk> = Vec::new();
    for (&id, base) in bases.iter() {
        all_disks.extend(push::collect_base_disks(
            id,
            base.x,
            base.y,
            &base.grid,
            balance,
        ));
    }
    for (id, dx, dy) in push::compute_base_push_deltas(&all_disks, dt_sec, balance) {
        if let Some(base) = bases.get_mut(&id) {
            let old_x = base.x;
            let old_y = base.y;
            let zr = rings::zone_radius(base.grid.hq_level(), balance);
            base.x += dx;
            base.y += dy;
            carry_patrol_drones(id, old_x, old_y, dx, dy, zr, drones);
        }
    }
}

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
