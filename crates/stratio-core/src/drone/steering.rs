//! Полярное руление дронов, орбита, тревога гарнизона, затухание `recoil_vel`,
//! расталкивание соседей и поле давления 3 колец (`docs/architecture.md` §4, §7, §8).

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::PI;

use crate::combat::{self, TargetSlot};
use crate::config::BalanceConfig;
use crate::world::PlayerBase;

use super::model::{Drone, DroneKind, DroneState, SquadTarget};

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
    let mut out = Vec::with_capacity((steps + 1) * 2);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let (px, py) = polar_lerp(from_x, from_y, to_x, to_y, t);
        out.push(px);
        out.push(py);
    }
    out
}

/// Продвигает всех живых дронов комнаты на шаг `dt_sec`:
/// переходы `DroneState`, полярное руление, боевое сближение, отдача, расталкивание и давление колец.
pub fn step_drones(
    drones: &mut Vec<Drone>,
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || drones.is_empty() {
        return;
    }

    let hex_size = balance.world.hex_size;
    let recoil_decay = (1.0 - RECOIL_DAMPING_PER_SEC * dt_sec).clamp(0.0, 1.0);

    // Считаем размер активного отряда каждого игрока один раз за тик.
    let mut squad_counts: HashMap<u32, usize> = HashMap::new();
    for d in drones.iter() {
        if d.state.is_squad() {
            *squad_counts.entry(d.owner_id).or_insert(0) += 1;
        }
    }

    let mut next_positions: Vec<(f32, f32)> = Vec::with_capacity(drones.len());

    for idx in 0..drones.len() {
        let drone_copy = drones[idx];
        let Some(base) = bases.get(&drone_copy.owner_id) else {
            drones[idx].hp = 0.0;
            next_positions.push((drone_copy.x, drone_copy.y));
            continue;
        };

        let welzl_r = base.grid.welzl().radius;
        let spec = balance.drones.spec(drone_copy.kind);
        let current_ring = ring_of_point(drone_copy.x, drone_copy.y, balance);
        let intruder_tiers = if base.combat.shield.is_ring_pressure_immune() {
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
        let step = speed * dt_sec;

        let (target_xy, focus_building) = resolve_squad_target(base, bases, hex_size);

        // 1. Переходы автомата `DroneState` (докинг домой и прибытие в зону цели).
        let r_dock = dock_radius(welzl_r, balance);
        let mut next_state = drone_copy.state;
        if next_state.is_squad() {
            match target_xy {
                None => next_state = DroneState::Garrison,
                Some((tx, ty)) => {
                    let target_in_dock = (tx - base.x).hypot(ty - base.y) <= r_dock;
                    let drone_in_dock = (drone_copy.x - base.x).hypot(drone_copy.y - base.y) <= r_dock;
                    if target_in_dock && drone_in_dock {
                        next_state = DroneState::Garrison;
                    } else if next_state == DroneState::SquadTransit {
                        // Стрелок переходит в боевой режим `SquadOrbit`, как только входит в дальность стрельбы.
                        let arrive_r = if drone_copy.kind == DroneKind::Shooter {
                            balance.drones.manual_arrive_radius.max(spec.range * 0.90)
                        } else {
                            balance.drones.manual_arrive_radius
                        };
                        if (tx - drone_copy.x).hypot(ty - drone_copy.y) <= arrive_r {
                            next_state = DroneState::SquadOrbit;
                        }
                    }
                }
            }
        }

        // 2. Поиск боевой цели погони (во время `SquadTransit` дрон строго идёт по полярной дуге).
        let aggro_goal = match next_state {
            DroneState::SquadTransit => None,
            DroneState::SquadOrbit => combat::pick_aggro_target(
                &drone_copy,
                spec.aggro_range,
                focus_building,
                bases,
                drones,
                balance,
            ),
            DroneState::Garrison => {
                let alarm = base.combat.last_attacked_sec <= balance.drones.garrison_alarm_sec;
                let leash = welzl_r + balance.drones.garrison_alarm_extra_radius;
                let search_r = if alarm { leash } else { spec.aggro_range };
                combat::pick_aggro_target(
                    &drone_copy,
                    search_r,
                    base.combat.manual_focus,
                    bases,
                    drones,
                    balance,
                )
                .filter(|&(gx, gy)| (gx - base.x).hypot(gy - base.y) <= leash)
            }
        };

        // 3. Считаем новую позицию строго по состоянию `next_state`.
        let drone = &mut drones[idx];
        drone.state = next_state;

        let (mut nx, mut ny) = if let Some((gx, gy)) = aggro_goal {
            let stop_dist = if drone.kind == DroneKind::Shooter {
                spec.range * 0.85
            } else {
                0.0
            };
            move_toward_stop(drone.x, drone.y, gx, gy, stop_dist, step)
        } else {
            match (drone.state, target_xy) {
                (DroneState::SquadTransit, Some((tx, ty))) => {
                    let dist = (tx - drone.x).hypot(ty - drone.y);
                    let (dir_x, dir_y) = polar_step_direction(drone.x, drone.y, tx, ty);
                    let travel = step.min(dist);
                    (drone.x + dir_x * travel, drone.y + dir_y * travel)
                }
                (DroneState::SquadOrbit, Some((tx, ty))) => {
                    let count = squad_counts.get(&drone.owner_id).copied().unwrap_or(1);
                    let orbit_r = if count <= 8 {
                        SQUAD_ORBIT_SINGLE_R
                    } else if drone.id % 2 == 0 {
                        SQUAD_ORBIT_INNER_R
                    } else {
                        SQUAD_ORBIT_OUTER_R
                    };
                    step_orbit(drone, tx, ty, orbit_r, SQUAD_ORBIT_RAD_PER_SEC, step, dt_sec)
                }
                _ => step_orbit(
                    drone,
                    base.x,
                    base.y,
                    welzl_r + GARRISON_ORBIT_EXTRA,
                    GARRISON_ORBIT_RAD_PER_SEC,
                    step,
                    dt_sec,
                ),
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
    bases: &BTreeMap<u32, PlayerBase>,
    hex_size: f32,
) -> (Option<(f32, f32)>, Option<TargetSlot>) {
    match base.squad.order.target() {
        None => (None, None),
        Some(SquadTarget::Point { x, y }) => (Some((x, y)), None),
        Some(SquadTarget::Entity {
            target_player_id,
            slot,
            last_x,
            last_y,
        }) => {
            if let Some(tb) = bases.get(&target_player_id)
                && tb.grid.has_building(slot)
            {
                let pos = combat::building_world_pos(tb, slot, hex_size);
                (
                    Some(pos),
                    Some(TargetSlot {
                        owner_id: target_player_id,
                        slot,
                    }),
                )
            } else {
                (Some((last_x, last_y)), None)
            }
        }
    }
}

fn step_orbit(
    drone: &mut Drone,
    center_x: f32,
    center_y: f32,
    orbit_r: f32,
    angular_speed: f32,
    max_step: f32,
    dt_sec: f32,
) -> (f32, f32) {
    drone.orbit_angle = shortest_angle_diff(0.0, drone.orbit_angle + angular_speed * dt_sec);
    let (sin_a, cos_a) = drone.orbit_angle.sin_cos();
    let goal_x = center_x + orbit_r * cos_a;
    let goal_y = center_y + orbit_r * sin_a;
    move_toward_stop(drone.x, drone.y, goal_x, goal_y, 0.0, max_step)
}

/// Интерполирует точку на полярной дуге от `(from_x, from_y)` к `(to_x, to_y)` при `t ∈ [0, 1]`.
fn polar_lerp(from_x: f32, from_y: f32, to_x: f32, to_y: f32, t: f32) -> (f32, f32) {
    let r1 = from_x.hypot(from_y);
    let r2 = to_x.hypot(to_y);
    let theta1 = from_y.atan2(from_x);
    let dtheta = shortest_angle_diff(theta1, to_y.atan2(to_x));

    if r1 < 1.0 || r2 < 1.0 || dtheta.abs() < 0.05 {
        return (from_x + (to_x - from_x) * t, from_y + (to_y - from_y) * t);
    }
    let r = r1 + (r2 - r1) * t;
    let (sin_t, cos_t) = (theta1 + dtheta * t).sin_cos();
    (r * cos_t, r * sin_t)
}

fn polar_step_direction(from_x: f32, from_y: f32, to_x: f32, to_y: f32) -> (f32, f32) {
    let (nx, ny) = polar_lerp(from_x, from_y, to_x, to_y, 0.15);
    let dx = nx - from_x;
    let dy = ny - from_y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        (0.0, 0.0)
    } else {
        (dx / len, dy / len)
    }
}

fn apply_neighbor_separation(drones: &mut [Drone], dt_sec: f32, balance: &BalanceConfig) {
    let len = drones.len();
    let mut offsets: Vec<(f32, f32)> = vec![(0.0, 0.0); len];
    let push_factor = 0.5 * (SEPARATION_PUSH_PER_SEC * dt_sec).min(0.5);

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

            let push = (min_dist - dist) * push_factor;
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

fn shortest_angle_diff(from: f32, to: f32) -> f32 {
    let mut diff = (to - from) % (2.0 * PI);
    if diff > PI {
        diff -= 2.0 * PI;
    } else if diff < -PI {
        diff += 2.0 * PI;
    }
    diff
}
