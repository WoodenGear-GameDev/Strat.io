//! Руление дронов: 2 роли (`Garrison` / `Squad`), абсолютные приказы, обход препятствий,
//! тревога гарнизона (только по дронам), затухание `recoil_vel`, расталкивание и давление колец (`docs/architecture.md` §4, §8).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::targeting;
use crate::types::DroneKind;
use crate::world::{Attractor, Crystal, Drone, DroneState, PlayerBase, SquadTarget};

use super::navigation;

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
    attractors: &[Attractor],
    crystals: &[Crystal],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || drones.is_empty() {
        return;
    }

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
        // Системный Улей имеет `hq_level = 2`, но живёт в Кольце 1 — поле давления на его дронов не действует.
        let intruder_tiers = if base.is_hive() || base.combat.shield.is_ring_pressure_immune() {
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

        // Автовозврат в гарнизон, если приказ сброшен или цель и дрон оба внутри `R_dock`.
        let squad_target = if drone_copy.state.is_squad() {
            resolve_active_squad_target(
                &drone_copy,
                base,
                welzl_r,
                bases,
                attractors,
                crystals,
                balance,
            )
        } else {
            None
        };
        let next_state = if squad_target.is_some() {
            DroneState::Squad
        } else {
            DroneState::Garrison
        };

        // Гарнизон ищет вражеских дронов (высший приоритет), иначе ближайший кристалл вокруг базы.
        let garrison_target = if next_state == DroneState::Garrison {
            let alarm = base.combat.last_attacked_sec <= balance.drones.garrison_alarm_sec;
            let leash = welzl_r + balance.drones.garrison_alarm_extra_radius;
            let search_r = if alarm { leash } else { spec.aggro_range };
            let enemy_goal = targeting::find_nearest_enemy_drone(
                drone_copy.owner_id,
                drone_copy.x,
                drone_copy.y,
                search_r,
                drones,
            )
            .map(|enemy_idx| (drones[enemy_idx].x, drones[enemy_idx].y, 0.0_f32))
            .filter(|&(gx, gy, _)| (gx - base.x).hypot(gy - base.y) <= leash);

            enemy_goal.or_else(|| {
                let crystal_leash = welzl_r + balance.drones.manual_arrive_radius;
                let mut best: Option<((f32, f32, f32), f32)> = None;
                for c in crystals {
                    if c.hp <= 0.0 || (c.x - base.x).hypot(c.y - base.y) > crystal_leash {
                        continue;
                    }
                    let dist_sq = (c.x - drone_copy.x).powi(2) + (c.y - drone_copy.y).powi(2);
                    if best.is_none_or(|(_, best_sq)| dist_sq < best_sq) {
                        best = Some(((c.x, c.y, c.radius), dist_sq));
                    }
                }
                best.map(|(goal, _)| goal)
            })
        } else {
            None
        };

        // В зоне `Point(x, y)` ищем ближайшую цель (дрон → здание → Аттрактор/Кристалл) до захвата `&mut`.
        let point_zone_goal = match squad_target {
            Some(SquadTarget::Point { x, y })
                if (x - drone_copy.x).hypot(y - drone_copy.y)
                    <= balance.drones.manual_arrive_radius =>
            {
                targeting::find_point_zone_goal(
                    drone_copy.owner_id,
                    drone_copy.x,
                    drone_copy.y,
                    x,
                    y,
                    balance.drones.manual_arrive_radius,
                    bases,
                    drones,
                    attractors,
                    crystals,
                    balance,
                )
            }
            _ => None,
        };

        let drone = &mut drones[idx];
        drone.state = next_state;

        let (mut nx, mut ny) = match squad_target {
            Some(SquadTarget::Point { x, y })
                if (x - drone.x).hypot(y - drone.y) <= balance.drones.manual_arrive_radius =>
            {
                if let Some((gx, gy, tr)) = point_zone_goal {
                    let stop = approach_stop_dist(drone.kind, spec.range, spec.radius, tr);
                    navigation::steer_to_point(drone, (gx, gy), stop, step, bases, balance)
                } else {
                    let count = squad_counts.get(&drone.owner_id).copied().unwrap_or(1);
                    let orbit_r = if count <= 8 {
                        SQUAD_ORBIT_SINGLE_R
                    } else if drone.id % 2 == 0 {
                        SQUAD_ORBIT_INNER_R
                    } else {
                        SQUAD_ORBIT_OUTER_R
                    };
                    step_orbit(drone, (x, y), orbit_r, SQUAD_ORBIT_RAD_PER_SEC, step, dt_sec)
                }
            }
            Some(SquadTarget::Point { x, y }) => {
                navigation::steer_to_point(drone, (x, y), 0.0, step, bases, balance)
            }
            Some(SquadTarget::Entity { target_player_id, slot, last_x, last_y }) => {
                if let Some(tb) = bases.get(&target_player_id) && tb.grid.has_building(slot) {
                    navigation::steer_to_building(drone, tb, slot, step, bases, balance)
                } else {
                    navigation::steer_to_point(drone, (last_x, last_y), 0.0, step, bases, balance)
                }
            }
            Some(SquadTarget::Attractor { attractor_id, last_x, last_y }) => {
                let (goal, ar) = attractors
                    .iter()
                    .find(|a| a.id == attractor_id && a.hp > 0.0)
                    .map_or(((last_x, last_y), 0.0), |a| ((a.x, a.y), a.radius));
                let stop = approach_stop_dist(drone.kind, spec.range, spec.radius, ar);
                navigation::steer_to_point(drone, goal, stop, step, bases, balance)
            }
            Some(SquadTarget::Crystal { crystal_id, last_x, last_y }) => {
                let (goal, cr) = crystals
                    .iter()
                    .find(|c| c.id == crystal_id && c.hp > 0.0)
                    .map_or(((last_x, last_y), 0.0), |c| ((c.x, c.y), c.radius));
                let stop = approach_stop_dist(drone.kind, spec.range, spec.radius, cr);
                navigation::steer_to_point(drone, goal, stop, step, bases, balance)
            }
            None => match garrison_target {
                Some((gx, gy, tr)) => {
                    let stop = approach_stop_dist(drone.kind, spec.range, spec.radius, tr);
                    navigation::move_toward_stop((drone.x, drone.y), (gx, gy), stop, step)
                }
                None => step_orbit(drone, (base.x, base.y), welzl_r + GARRISON_ORBIT_EXTRA, GARRISON_ORBIT_RAD_PER_SEC, step, dt_sec),
            },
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
        (drone.x, drone.y) = arena::clamp_to_radius(drone.x, drone.y, max_r);
    }
}

fn resolve_active_squad_target(
    drone: &Drone,
    base: &PlayerBase,
    welzl_r: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    balance: &BalanceConfig,
) -> Option<SquadTarget> {
    let target = base.squad.order.target()?;
    let (tx, ty) = match target {
        SquadTarget::Point { x, y } => (x, y),
        SquadTarget::Entity {
            target_player_id,
            slot,
            last_x,
            last_y,
        } => bases
            .get(&target_player_id)
            .filter(|tb| tb.grid.has_building(slot))
            .map_or((last_x, last_y), |tb| {
                arena::slot_world_pos(tb.x, tb.y, slot, balance.world.hex_size)
            }),
        SquadTarget::Attractor {
            attractor_id,
            last_x,
            last_y,
        } => attractors
            .iter()
            .find(|a| a.id == attractor_id && a.hp > 0.0)
            .map_or((last_x, last_y), |a| (a.x, a.y)),
        SquadTarget::Crystal {
            crystal_id,
            last_x,
            last_y,
        } => crystals
            .iter()
            .find(|c| c.id == crystal_id && c.hp > 0.0)
            .map_or((last_x, last_y), |c| (c.x, c.y)),
    };

    let r_dock = dock_radius(welzl_r, balance);
    let target_in_dock = (tx - base.x).hypot(ty - base.y) <= r_dock;
    let drone_in_dock = (drone.x - base.x).hypot(drone.y - base.y) <= r_dock;
    if target_in_dock && drone_in_dock {
        None
    } else {
        Some(target)
    }
}

/// Дистанция сближения с целью: Стрелок держит `0.85 * range + target_r`, а ближние дроны
/// останавливаются на краю контакта `drone_r + target_r - 1.0`, чтобы не проскакивать через центр
/// мелких целей (кристаллов) и получать честный отскок назад в `melee.rs`.
fn approach_stop_dist(kind: DroneKind, spec_range: f32, drone_r: f32, target_r: f32) -> f32 {
    if kind == DroneKind::Shooter {
        spec_range * 0.85 + target_r
    } else if target_r > 0.0 {
        (drone_r + target_r - 1.0).max(0.0)
    } else {
        0.0
    }
}

fn step_orbit(
    drone: &mut Drone,
    center: (f32, f32),
    orbit_r: f32,
    angular_speed: f32,
    max_step: f32,
    dt_sec: f32,
) -> (f32, f32) {
    drone.orbit_angle = arena::shortest_angle_diff(0.0, drone.orbit_angle + angular_speed * dt_sec);
    let (sin_a, cos_a) = drone.orbit_angle.sin_cos();
    let goal = (center.0 + orbit_r * cos_a, center.1 + orbit_r * sin_a);
    navigation::move_toward_stop((drone.x, drone.y), goal, 0.0, max_step)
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
                    let (nx, ny) = arena::safe_unit_dir(dx, dy, dist_sq.sqrt());
                    d.x = bx + nx * min_dist;
                    d.y = by + ny * min_dist;
                }
            }
        }
    }
}
