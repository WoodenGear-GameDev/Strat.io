//! Полярное руление дронов, орбита, патруль/тревога гарнизона, затухание `recoil_vel`,
//! разталкивание соседей и поле давления 3 колец (`docs/architecture.md` §4, §7, §8).

use std::collections::HashMap;
use std::f32::consts::PI;

use crate::combat;
use crate::config::BalanceConfig;
use crate::grid;
use crate::world::PlayerBase;

use super::model::{Drone, DroneKind, DroneRole, SquadTarget};

/// Отступ патруля гарнизона за пределы окружности Вельцля базы (в мировых пикселях).
const GARRISON_ORBIT_EXTRA: f32 = 14.0;
const GARRISON_ORBIT_RAD_PER_SEC: f32 = 0.85;
const SQUAD_ORBIT_SINGLE_R: f32 = 52.0;
const SQUAD_ORBIT_INNER_R: f32 = 44.0;
const SQUAD_ORBIT_OUTER_R: f32 = 76.0;
const SQUAD_ORBIT_RAD_PER_SEC: f32 = 1.15;
const SEPARATION_PUSH_PER_SEC: f32 = 6.0;
/// Скорость затухания серверного вектора отдачи `recoil_vel` (гасится за ~3–5 тиков).
const RECOIL_DAMPING_PER_SEC: f32 = 11.0;

/// Возвращает радиус докинга базы `R_dock = welzl_r + dock_extra_hexes * hex_size`.
pub fn dock_radius(welzl_r: f32, balance: &BalanceConfig) -> f32 {
    welzl_r + balance.drones.dock_extra_hexes * balance.world.hex_size
}

/// Определяет номер кольца арены (`1`, `2` или `3`) для мировой точки `(x, y)`.
pub fn ring_of_point(x: f32, y: f32, balance: &BalanceConfig) -> u8 {
    let r = x.hypot(y);
    if r <= balance.world.ring1_radius {
        1
    } else if r <= balance.world.ring2_radius {
        2
    } else {
        3
    }
}

/// Строит точки полярной дуги от `(from_x, from_y)` к `(to_x, to_y)` для отрисовки маршрута.
pub fn sample_polar_arc(
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    segments: usize,
) -> Vec<f32> {
    let steps = segments.max(1);
    let r1 = from_x.hypot(from_y);
    let r2 = to_x.hypot(to_y);
    let use_linear = r1 < 1.0 || r2 < 1.0;

    let theta1 = from_y.atan2(from_x);
    let theta2 = to_y.atan2(to_x);
    let dtheta = shortest_angle_diff(theta1, theta2);

    let mut out = Vec::with_capacity((steps + 1) * 2);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let (px, py) = if use_linear || dtheta.abs() < 0.05 {
            (from_x + (to_x - from_x) * t, from_y + (to_y - from_y) * t)
        } else {
            let r = r1 + (r2 - r1) * t;
            let theta = theta1 + dtheta * t;
            let (sin_t, cos_t) = theta.sin_cos();
            (r * cos_t, r * sin_t)
        };
        out.push(px);
        out.push(py);
    }
    out
}

/// Продвигает всех живых дронов комнаты на шаг `dt_sec`:
/// полярное руление, боевое сближение, тревога гарнизона, затухание `recoil_vel`,
/// разталкивание соседей и поле давления колец (отключено под `hq_upgrade_shield`).
pub fn step_drones(
    drones: &mut Vec<Drone>,
    bases: &HashMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || drones.is_empty() {
        return;
    }

    let hex_size = balance.world.hex_size;
    let recoil_decay = (1.0 - RECOIL_DAMPING_PER_SEC * dt_sec).clamp(0.0, 1.0);
    let mut next_positions: Vec<(f32, f32)> = Vec::with_capacity(drones.len());

    for idx in 0..drones.len() {
        let drone_copy = drones[idx];
        let Some(base) = bases.get(&drone_copy.owner_id) else {
            drones[idx].hp = 0.0;
            next_positions.push((drone_copy.x, drone_copy.y));
            continue;
        };

        let welzl_r = grid::open_hexes_enclosing_circle(base.grid.open_hexes(), hex_size).radius;
        let squad_count = drones
            .iter()
            .filter(|d| d.owner_id == drone_copy.owner_id && d.role == DroneRole::Squad)
            .count();

        let spec = balance.drones.spec(drone_copy.kind);
        let current_ring = ring_of_point(drone_copy.x, drone_copy.y, balance);
        let intruder_tiers = if base.hq_upgrade_shield {
            0
        } else {
            base.grid.hq_level().saturating_sub(current_ring)
        };
        let speed_mult = if intruder_tiers > 0 {
            (1.0 - balance.drones.cross_ring_speed_step * (intruder_tiers as f32))
                .max(balance.drones.cross_ring_speed_floor)
        } else {
            1.0
        };
        let speed = spec.speed * speed_mult;

        // Определяем целевую точку `SquadTarget` и фокус на вражеском здании (если задан).
        let (target_xy, focus_building) = resolve_squad_target(base, bases, hex_size);

        // Ищем боевую цель погони: для отряда после выхода из `en_route_manual`,
        // либо для гарнизона при тревоге (`2.2` с в `welzl_r + 385`) / враге в `aggro_range`.
        let aggro_goal = if drone_copy.role == DroneRole::Squad {
            if !drone_copy.en_route_manual || focus_building.is_some() {
                combat::pick_aggro_target(
                    &drone_copy,
                    spec.aggro_range,
                    focus_building,
                    bases,
                    drones,
                    balance,
                )
            } else {
                None
            }
        } else {
            let alarm = base.last_attacked_sec <= balance.drones.garrison_alarm_sec;
            let search_r = if alarm {
                welzl_r + balance.drones.garrison_alarm_extra_radius
            } else {
                spec.aggro_range
            };
            combat::pick_aggro_target(
                &drone_copy,
                search_r,
                base.manual_focus,
                bases,
                drones,
                balance,
            )
            .filter(|&(gx, gy)| {
                let leash = welzl_r + balance.drones.garrison_alarm_extra_radius;
                (gx - base.x).hypot(gy - base.y) <= leash
            })
        };

        let drone = &mut drones[idx];

        // Автоперевод в гарнизон, если цель внутри `R_dock` и дрон уже в `R_dock`.
        let r_dock = dock_radius(welzl_r, balance);
        if drone.role == DroneRole::Squad {
            match target_xy {
                None => {
                    drone.role = DroneRole::Garrison;
                    drone.en_route_manual = false;
                }
                Some((tx, ty)) => {
                    let target_in_dock = (tx - base.x).hypot(ty - base.y) <= r_dock;
                    let drone_in_dock = (drone.x - base.x).hypot(drone.y - base.y) <= r_dock;
                    if target_in_dock && drone_in_dock {
                        drone.role = DroneRole::Garrison;
                        drone.en_route_manual = false;
                    }
                }
            }
        }

        let (mut nx, mut ny) = if let Some((gx, gy)) = aggro_goal {
            // Стрелок держит рабочую дистанцию `0.85 * range`, Рейдер и Титан идут вплотную.
            let stop_dist = if drone.kind == DroneKind::Shooter {
                spec.range * 0.85
            } else {
                0.0
            };
            move_toward_stop(drone.x, drone.y, gx, gy, stop_dist, speed * dt_sec)
        } else {
            match (drone.role, target_xy) {
                (DroneRole::Squad, Some((tx, ty))) => {
                    step_squad_drone(drone, tx, ty, squad_count, speed, dt_sec, balance)
                }
                _ => step_garrison_drone(drone, base.x, base.y, welzl_r, speed, dt_sec),
            }
        };

        // Применяем и затухаем вектор отдачи `recoil_vel` (гибридный контактный отскок / щит).
        nx += drone.recoil_vx * dt_sec;
        ny += drone.recoil_vy * dt_sec;
        drone.recoil_vx *= recoil_decay;
        drone.recoil_vy *= recoil_decay;

        if intruder_tiers > 0 {
            let dps =
                drone.max_hp * balance.drones.cross_ring_dps_per_tier * (intruder_tiers as f32);
            drone.hp = (drone.hp - dps * dt_sec).max(0.0);
        }

        next_positions.push((nx, ny));
    }

    for (drone, (nx, ny)) in drones.iter_mut().zip(next_positions) {
        drone.x = nx;
        drone.y = ny;
    }

    apply_neighbor_separation(drones, dt_sec, balance);

    let map_radius = balance.world.map_radius;
    drones.retain_mut(|drone| {
        if drone.hp <= 0.0 {
            return false;
        }
        let max_r = (map_radius - balance.drones.spec(drone.kind).radius).max(1.0);
        let r = drone.x.hypot(drone.y);
        if r > max_r {
            let scale = max_r / r;
            drone.x *= scale;
            drone.y *= scale;
        }
        true
    });
}

fn resolve_squad_target(
    base: &PlayerBase,
    bases: &HashMap<u32, PlayerBase>,
    hex_size: f32,
) -> (Option<(f32, f32)>, Option<(u32, crate::building::SlotId)>) {
    match base.squad_target {
        SquadTarget::None => (None, None),
        SquadTarget::Point { x, y } => (Some((x, y)), None),
        SquadTarget::Entity {
            target_player_id,
            slot,
            last_x,
            last_y,
        } => {
            if let Some(tb) = bases.get(&target_player_id)
                && tb.grid.has_building(slot)
            {
                let pos = combat::building_world_pos(tb, slot, hex_size);
                (Some(pos), Some((target_player_id, slot)))
            } else {
                (Some((last_x, last_y)), None)
            }
        }
    }
}

fn step_garrison_drone(
    drone: &mut Drone,
    base_x: f32,
    base_y: f32,
    welzl_r: f32,
    speed: f32,
    dt_sec: f32,
) -> (f32, f32) {
    drone.orbit_angle = wrap_angle(drone.orbit_angle + GARRISON_ORBIT_RAD_PER_SEC * dt_sec);
    let orbit_r = welzl_r + GARRISON_ORBIT_EXTRA;
    let (sin_a, cos_a) = drone.orbit_angle.sin_cos();
    let goal_x = base_x + orbit_r * cos_a;
    let goal_y = base_y + orbit_r * sin_a;
    move_toward_stop(drone.x, drone.y, goal_x, goal_y, 0.0, speed * dt_sec)
}

fn step_squad_drone(
    drone: &mut Drone,
    tx: f32,
    ty: f32,
    squad_count: usize,
    speed: f32,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> (f32, f32) {
    let dist_to_target = (tx - drone.x).hypot(ty - drone.y);
    if dist_to_target <= balance.drones.manual_arrive_radius {
        drone.en_route_manual = false;
    }

    let step = speed * dt_sec;
    if drone.en_route_manual {
        let (dir_x, dir_y) = polar_step_direction(drone.x, drone.y, tx, ty);
        let travel = step.min(dist_to_target);
        return (drone.x + dir_x * travel, drone.y + dir_y * travel);
    }

    drone.orbit_angle = wrap_angle(drone.orbit_angle + SQUAD_ORBIT_RAD_PER_SEC * dt_sec);
    let orbit_r = if squad_count <= 8 {
        SQUAD_ORBIT_SINGLE_R
    } else if drone.id % 2 == 0 {
        SQUAD_ORBIT_INNER_R
    } else {
        SQUAD_ORBIT_OUTER_R
    };
    let (sin_a, cos_a) = drone.orbit_angle.sin_cos();
    let goal_x = tx + orbit_r * cos_a;
    let goal_y = ty + orbit_r * sin_a;
    move_toward_stop(drone.x, drone.y, goal_x, goal_y, 0.0, step)
}

fn polar_step_direction(from_x: f32, from_y: f32, to_x: f32, to_y: f32) -> (f32, f32) {
    let r1 = from_x.hypot(from_y);
    let r2 = to_x.hypot(to_y);
    let dtheta = shortest_angle_diff(from_y.atan2(from_x), to_y.atan2(to_x));

    if r1 < 1.0 || r2 < 1.0 || dtheta.abs() < 0.05 {
        return normalize_dir(to_x - from_x, to_y - from_y);
    }

    let t = 0.15;
    let r_next = r1 + (r2 - r1) * t;
    let theta_next = from_y.atan2(from_x) + dtheta * t;
    let (sin_t, cos_t) = theta_next.sin_cos();
    normalize_dir(r_next * cos_t - from_x, r_next * sin_t - from_y)
}

fn apply_neighbor_separation(drones: &mut [Drone], dt_sec: f32, balance: &BalanceConfig) {
    let len = drones.len();
    let mut offsets: Vec<(f32, f32)> = vec![(0.0, 0.0); len];

    for i in 0..len {
        let r_i = balance.drones.spec(drones[i].kind).radius;
        for j in (i + 1)..len {
            let r_j = balance.drones.spec(drones[j].kind).radius;
            let min_dist = r_i + r_j + 2.0;
            let dx = drones[j].x - drones[i].x;
            let dy = drones[j].y - drones[i].y;
            let dist = dx.hypot(dy);
            if dist >= min_dist {
                continue;
            }

            let overlap = min_dist - dist;
            let push = overlap * 0.5 * (SEPARATION_PUSH_PER_SEC * dt_sec).min(0.5);
            let (nx, ny) = if dist > 1e-3 {
                (dx / dist, dy / dist)
            } else {
                let angle = (i as f32) * 1.618;
                (angle.cos(), angle.sin())
            };

            offsets[i].0 -= nx * push;
            offsets[i].1 -= ny * push;
            offsets[j].0 += nx * push;
            offsets[j].1 += ny * push;
        }
    }

    for (drone, (ox, oy)) in drones.iter_mut().zip(offsets) {
        drone.x += ox;
        drone.y += oy;
    }
}

fn move_toward_stop(
    x: f32,
    y: f32,
    goal_x: f32,
    goal_y: f32,
    stop_dist: f32,
    max_step: f32,
) -> (f32, f32) {
    let dx = goal_x - x;
    let dy = goal_y - y;
    let dist = dx.hypot(dy);
    if dist <= stop_dist + 1e-3 || dist < 1e-4 {
        return (x, y);
    }
    let step = max_step.min(dist - stop_dist);
    (x + (dx / dist) * step, y + (dy / dist) * step)
}

fn normalize_dir(dx: f32, dy: f32) -> (f32, f32) {
    let len = dx.hypot(dy);
    if len < 1e-4 {
        (0.0, 0.0)
    } else {
        (dx / len, dy / len)
    }
}

fn shortest_angle_diff(from: f32, to: f32) -> f32 {
    let mut diff = (to - from) % (2.0 * PI);
    if diff > PI {
        diff -= 2.0 * PI;
    } else if diff < -PI {
        diff += 2.0 * PI;
    }
    diff
}

fn wrap_angle(angle: f32) -> f32 {
    shortest_angle_diff(0.0, angle)
}
