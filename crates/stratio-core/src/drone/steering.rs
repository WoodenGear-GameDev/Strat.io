//! Полярное руление дронов, орбита, тревога гарнизона, затухание `recoil_vel`,
//! расталкивание соседей, выталкивание от живых зданий и поле давления колец (`docs/architecture.md` §4, §8, §10).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::targeting;
use crate::types::{DroneKind, TargetSlot};
use crate::world::{Drone, DroneState, PlayerBase, SquadTarget};

const GARRISON_ORBIT_EXTRA: f32 = 14.0;
const GARRISON_ORBIT_RAD_PER_SEC: f32 = 0.85;
const SQUAD_ORBIT_SINGLE_R: f32 = 52.0;
const SQUAD_ORBIT_INNER_R: f32 = 44.0;
const SQUAD_ORBIT_OUTER_R: f32 = 76.0;
const SQUAD_ORBIT_RAD_PER_SEC: f32 = 1.15;
const SEPARATION_PUSH_PER_SEC: f32 = 6.0;
const RECOIL_DAMPING_PER_SEC: f32 = 11.0;

/// Возвращает радиус докинга базы `R_dock = welzl_r + dock_extra_hexes * hex_size`.
pub fn dock_radius(welzl_r: f32, balance: &BalanceConfig) -> f32 {
    welzl_r + balance.drones.dock_extra_hexes * balance.world.hex_size
}

/// Продвигает всех живых дронов комнаты на шаг `dt_sec`.
/// Умершие от давления колец дроны помечаются `hp = 0.0` и удаляются единым проходом в Фазе 5
/// (`combat::resolve_destructions`), чтобы `CoreEvent::DroneKilled` честно фиксировал их гибель.
pub(crate) fn step_drones(
    drones: &mut [Drone],
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || drones.is_empty() {
        return;
    }

    let hex_size = balance.world.hex_size;
    let recoil_decay = (1.0 - RECOIL_DAMPING_PER_SEC * dt_sec).clamp(0.0, 1.0);

    let mut squad_counts: BTreeMap<u32, usize> = BTreeMap::new();
    for d in drones.iter() {
        if d.hp > 0.0 && d.state.is_squad() {
            *squad_counts.entry(d.owner_id).or_insert(0) += 1;
        }
    }

    let mut next_positions: Vec<(f32, f32)> = Vec::with_capacity(drones.len());
    for idx in 0..drones.len() {
        let drone_copy = drones[idx];
        if drone_copy.hp <= 0.0 {
            next_positions.push((drone_copy.x, drone_copy.y));
            continue;
        }
        let Some(base) = bases.get(&drone_copy.owner_id) else {
            drones[idx].hp = 0.0;
            next_positions.push((drone_copy.x, drone_copy.y));
            continue;
        };

        let welzl_r = base.grid.welzl().radius;
        let spec = balance.drones.spec(drone_copy.kind);
        let current_ring = arena::ring_of_point(drone_copy.x, drone_copy.y, balance);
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
        let step = spec.speed * speed_mult * dt_sec;

        let (target_xy, focus_building) = resolve_squad_target(base, bases, hex_size);
        let next_state = step_drone_state(&drone_copy, base, welzl_r, target_xy, spec.range, balance);

        let aggro_goal = match next_state {
            DroneState::SquadTransit => None,
            DroneState::SquadOrbit => targeting::pick_aggro_target(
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
                targeting::pick_aggro_target(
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
                    let (dir_x, dir_y) = arena::polar_step_direction(drone.x, drone.y, tx, ty);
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
    apply_building_pushout(drones, bases, balance);

    let map_radius = balance.world.map_radius;
    for drone in drones.iter_mut() {
        let max_r = (map_radius - balance.drones.spec(drone.kind).radius).max(1.0);
        let r = drone.x.hypot(drone.y);
        if r > max_r {
            let scale = max_r / r;
            drone.x *= scale;
            drone.y *= scale;
        }
    }
}

fn step_drone_state(
    drone: &Drone,
    base: &PlayerBase,
    welzl_r: f32,
    target_xy: Option<(f32, f32)>,
    shooter_range: f32,
    balance: &BalanceConfig,
) -> DroneState {
    let mut next_state = drone.state;
    if !next_state.is_squad() {
        return next_state;
    }
    let r_dock = dock_radius(welzl_r, balance);
    match target_xy {
        None => next_state = DroneState::Garrison,
        Some((tx, ty)) => {
            let target_in_dock = (tx - base.x).hypot(ty - base.y) <= r_dock;
            let drone_in_dock = (drone.x - base.x).hypot(drone.y - base.y) <= r_dock;
            if target_in_dock && drone_in_dock {
                next_state = DroneState::Garrison;
            } else if next_state == DroneState::SquadTransit {
                let arrive_r = if drone.kind == DroneKind::Shooter {
                    balance.drones.manual_arrive_radius.max(shooter_range * 0.90)
                } else {
                    balance.drones.manual_arrive_radius
                };
                if (tx - drone.x).hypot(ty - drone.y) <= arrive_r {
                    next_state = DroneState::SquadOrbit;
                }
            }
        }
    }
    next_state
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
                let pos = arena::slot_world_pos(tb.x, tb.y, slot, hex_size);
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
    drone.orbit_angle = arena::shortest_angle_diff(0.0, drone.orbit_angle + angular_speed * dt_sec);
    let (sin_a, cos_a) = drone.orbit_angle.sin_cos();
    let goal_x = center_x + orbit_r * cos_a;
    let goal_y = center_y + orbit_r * sin_a;
    move_toward_stop(drone.x, drone.y, goal_x, goal_y, 0.0, max_step)
}

fn apply_neighbor_separation(drones: &mut [Drone], dt_sec: f32, balance: &BalanceConfig) {
    let len = drones.len();
    let mut offsets: Vec<(f32, f32)> = vec![(0.0, 0.0); len];
    let push_factor = 0.5 * (SEPARATION_PUSH_PER_SEC * dt_sec).min(0.5);

    for i in 0..len {
        if drones[i].hp <= 0.0 {
            continue;
        }
        let r_i = balance.drones.spec(drones[i].kind).radius;
        for j in (i + 1)..len {
            if drones[j].hp <= 0.0 {
                continue;
            }
            let r_j = balance.drones.spec(drones[j].kind).radius;
            let min_dist = r_i + r_j + 2.0;
            let dx = drones[j].x - drones[i].x;
            let dy = drones[j].y - drones[i].y;
            let dist_sq = dx * dx + dy * dy;
            if dist_sq >= min_dist * min_dist {
                continue;
            }

            let dist = dist_sq.sqrt();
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

/// Мягкое выталкивание дронов от живых модулей баз (`br + my_r + 2.0`, `docs/architecture.md` §10).
/// Broad-phase по кэшированному кругу Вельцля пропускает далёкие базы за O(1).
fn apply_building_pushout(
    drones: &mut [Drone],
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) {
    let hex_size = balance.world.hex_size;
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let my_r = balance.drones.spec(d.kind).radius;
        for base in bases.values() {
            // Свои дроны могут спокойно пролетать над своей базой при спавне/гарнизоне.
            if base.id == d.owner_id {
                continue;
            }
            let welzl = base.grid.welzl();
            let broad_r = welzl.radius + my_r + 36.0;
            let bdx = d.x - (base.x + welzl.x);
            let bdy = d.y - (base.y + welzl.y);
            if bdx * bdx + bdy * bdy > broad_r * broad_r {
                continue;
            }

            for (&slot, b) in base.grid.buildings() {
                if b.hp <= 0.0 {
                    continue;
                }
                let br = balance.buildings.spec(b.kind).radius;
                let min_dist = br + my_r + 2.0;
                let (bx, by) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
                let dx = d.x - bx;
                let dy = d.y - by;
                let dist_sq = dx * dx + dy * dy;
                if dist_sq < min_dist * min_dist {
                    let dist = dist_sq.sqrt();
                    let (nx, ny) = if dist > 1e-3 {
                        (dx / dist, dy / dist)
                    } else {
                        (1.0, 0.0)
                    };
                    d.x = bx + nx * min_dist;
                    d.y = by + ny * min_dist;
                }
            }
        }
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
