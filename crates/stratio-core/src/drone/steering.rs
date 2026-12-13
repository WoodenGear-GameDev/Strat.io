//! Полярное руление дронов, орбита, патруль гарнизона, разталкивание и поле давления 3 колец.
//! Опирается на docs/architecture.md §4 и §8: полярное руление одинаково для всех дронов,
//! а штрафы скорости и урона во внутренних кольцах определяются уровнем Ядра владельца (`hq_level`).

use std::f32::consts::PI;

use crate::config::BalanceConfig;

use super::model::{Drone, DroneRole, SquadTarget};

/// Отступ патруля гарнизона за пределы окружности Вельцля базы (в мировых пикселях).
const GARRISON_ORBIT_EXTRA: f32 = 14.0;
/// Угловая скорость патруля гарнизона (рад/с).
const GARRISON_ORBIT_RAD_PER_SEC: f32 = 0.85;
/// Радиус одиночного кольца орбиты отряда (когда дронов в отряде `<= 8`).
const SQUAD_ORBIT_SINGLE_R: f32 = 52.0;
/// Внутренний и внешний радиусы двойного кольца орбиты отряда (когда дронов `> 8`).
const SQUAD_ORBIT_INNER_R: f32 = 44.0;
const SQUAD_ORBIT_OUTER_R: f32 = 76.0;
/// Угловая скорость вращения дронов на орбите вокруг цели (рад/с).
const SQUAD_ORBIT_RAD_PER_SEC: f32 = 1.15;
/// Сила мягкого разталкивания перекрывающихся дронов (доля перекрытия за секунду).
const SEPARATION_PUSH_PER_SEC: f32 = 6.0;

/// Компактная сводка о базе, нужная рулению дронов на один тик.
/// Не зависит от `world::PlayerBase`, чтобы одинаково работать на сервере и в оффлайн-клиенте.
#[derive(Clone, Copy)]
pub struct BaseSteeringInfo {
    pub owner_id: u32,
    pub x: f32,
    pub y: f32,
    pub welzl_r: f32,
    pub hq_level: u8,
    pub squad_target: SquadTarget,
}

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
/// Возвращает плоский массив `[x0, y0, x1, y1, ...]` из `segments + 1` точек.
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

/// Продвигает всех живых дронов на шаг `dt_sec`:
/// полярное руление, орбиту, патруль гарнизона, разталкивание соседей и урон от поля давления колец.
pub fn step_drones(
    drones: &mut Vec<Drone>,
    bases: &[BaseSteeringInfo],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || drones.is_empty() {
        return;
    }

    // 1. Двигаем каждого дрона по его роли (гарнизон / отряд).
    let mut next_positions: Vec<(f32, f32)> = Vec::with_capacity(drones.len());
    for idx in 0..drones.len() {
        let owner_id = drones[idx].owner_id;
        let Some(base) = bases.iter().find(|b| b.owner_id == owner_id) else {
            drones[idx].hp = 0.0;
            next_positions.push((drones[idx].x, drones[idx].y));
            continue;
        };

        let squad_count = drones
            .iter()
            .filter(|d| d.owner_id == owner_id && d.role == DroneRole::Squad)
            .count();

        let drone = &mut drones[idx];
        let spec = balance.drones.spec(drone.kind);

        // Поле давления колец зависит от уровня Ядра владельца (`hq_level`), а не от типа дрона.
        let current_ring = ring_of_point(drone.x, drone.y, balance);
        let intruder_tiers = base.hq_level.saturating_sub(current_ring);
        let speed_mult = if intruder_tiers > 0 {
            (1.0 - balance.drones.cross_ring_speed_step * (intruder_tiers as f32))
                .max(balance.drones.cross_ring_speed_floor)
        } else {
            1.0
        };
        let speed = spec.speed * speed_mult;

        // Автоперевод в гарнизон, если цель внутри `R_dock` и дрон уже долетел до `R_dock`.
        let r_dock = dock_radius(base.welzl_r, balance);
        if drone.role == DroneRole::Squad {
            match base.squad_target {
                SquadTarget::None => {
                    drone.role = DroneRole::Garrison;
                    drone.en_route_manual = false;
                }
                SquadTarget::Point { x: tx, y: ty } => {
                    let target_in_dock = (tx - base.x).hypot(ty - base.y) <= r_dock;
                    let drone_in_dock = (drone.x - base.x).hypot(drone.y - base.y) <= r_dock;
                    if target_in_dock && drone_in_dock {
                        drone.role = DroneRole::Garrison;
                        drone.en_route_manual = false;
                    }
                }
            }
        }

        let (nx, ny) = match (drone.role, base.squad_target) {
            (DroneRole::Squad, SquadTarget::Point { x: tx, y: ty }) => {
                step_squad_drone(drone, tx, ty, squad_count, speed, dt_sec, balance)
            }
            _ => step_garrison_drone(drone, base, speed, dt_sec),
        };

        if intruder_tiers > 0 {
            let dps = drone.max_hp
                * balance.drones.cross_ring_dps_per_tier
                * (intruder_tiers as f32);
            drone.hp = (drone.hp - dps * dt_sec).max(0.0);
        }

        next_positions.push((nx, ny));
    }

    // 2. Применяем новые позиции и простой проход разталкивания перекрывающихся соседей.
    for (drone, (nx, ny)) in drones.iter_mut().zip(next_positions) {
        drone.x = nx;
        drone.y = ny;
    }

    apply_neighbor_separation(drones, dt_sec, balance);

    // 3. Не выпускаем дронов за внешнюю границу арены и удаляем погибших.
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

/// Двигает дрон гарнизона по окружности Вельцля своей базы.
fn step_garrison_drone(
    drone: &mut Drone,
    base: &BaseSteeringInfo,
    speed: f32,
    dt_sec: f32,
) -> (f32, f32) {
    drone.orbit_angle = wrap_angle(drone.orbit_angle + GARRISON_ORBIT_RAD_PER_SEC * dt_sec);
    let orbit_r = base.welzl_r + GARRISON_ORBIT_EXTRA;
    let (sin_a, cos_a) = drone.orbit_angle.sin_cos();
    let goal_x = base.x + orbit_r * cos_a;
    let goal_y = base.y + orbit_r * sin_a;
    move_toward_linear(drone.x, drone.y, goal_x, goal_y, speed * dt_sec)
}

/// Двигает дрон активного отряда к точке `(tx, ty)`:
/// сначала полярной дугой (`en_route_manual`), затем по круговой орбите (1 или 2 кольца).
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
    move_toward_linear(drone.x, drone.y, goal_x, goal_y, step)
}

/// Вычисляет единичный вектор направления по полярной дуге из `(from_x, from_y)` к `(to_x, to_y)`.
fn polar_step_direction(from_x: f32, from_y: f32, to_x: f32, to_y: f32) -> (f32, f32) {
    let r1 = from_x.hypot(from_y);
    let r2 = to_x.hypot(to_y);
    let dtheta = shortest_angle_diff(from_y.atan2(from_x), to_y.atan2(to_x));

    // Если старт или цель в самом центре арены, либо точки лежат почти на одном луче — летим прямо.
    if r1 < 1.0 || r2 < 1.0 || dtheta.abs() < 0.05 {
        return normalize_dir(to_x - from_x, to_y - from_y);
    }

    // Берём точку на полярной дуге чуть впереди (`t = 0.15`) и направляем дрон на неё.
    let t = 0.15;
    let r_next = r1 + (r2 - r1) * t;
    let theta_next = from_y.atan2(from_x) + dtheta * t;
    let (sin_t, cos_t) = theta_next.sin_cos();
    normalize_dir(r_next * cos_t - from_x, r_next * sin_t - from_y)
}

/// Простой проход по парам дронов: мягко раздвигает перекрывающихся соседей.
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
                // Если два дрона совпали в одной точке — разводим их в разные стороны по углу.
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

/// Шагает по прямой от `(x, y)` к `(goal_x, goal_y)` не дальше `max_step`.
fn move_toward_linear(x: f32, y: f32, goal_x: f32, goal_y: f32, max_step: f32) -> (f32, f32) {
    let dx = goal_x - x;
    let dy = goal_y - y;
    let dist = dx.hypot(dy);
    if dist <= max_step || dist < 1e-4 {
        (goal_x, goal_y)
    } else {
        let scale = max_step / dist;
        (x + dx * scale, y + dy * scale)
    }
}

/// Возвращает единичный вектор `(dx, dy)` либо `(0.0, 0.0)` при нулевой длине.
fn normalize_dir(dx: f32, dy: f32) -> (f32, f32) {
    let len = dx.hypot(dy);
    if len < 1e-4 {
        (0.0, 0.0)
    } else {
        (dx / len, dy / len)
    }
}

/// Кратчайшая разница углов `to - from` в диапазоне `[-PI, PI]`.
fn shortest_angle_diff(from: f32, to: f32) -> f32 {
    let mut diff = (to - from) % (2.0 * PI);
    if diff > PI {
        diff -= 2.0 * PI;
    } else if diff < -PI {
        diff += 2.0 * PI;
    }
    diff
}

/// Удерживает угол в диапазоне `[-PI, PI]`, чтобы число не росло бесконечно.
fn wrap_angle(angle: f32) -> f32 {
    shortest_angle_diff(0.0, angle)
}
