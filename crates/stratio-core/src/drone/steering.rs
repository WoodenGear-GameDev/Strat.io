//! Руление дронов: 2 роли (`Garrison` / `Squad`), абсолютные приказы, обход препятствий,
//! тревога гарнизона (только по дронам), расталкивание и давление колец (`docs/architecture.md` §4, §8).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::config::BalanceConfig;
use crate::targeting;
use stratio_types::{DroneKind, OrderTarget, StaticTargetRef, TargetSlot};
use crate::world::{Attractor, Crystal, Drone, PlayerBase};

use super::navigation::{self, FlowCache};

const GARRISON_ORBIT_EXTRA: f32 = 14.0;
const GARRISON_ORBIT_RAD_PER_SEC: f32 = 0.85;
const SQUAD_ORBIT_SINGLE_R: f32 = 52.0;
const SQUAD_ORBIT_RAD_PER_SEC: f32 = 1.15;
const SEPARATION_PUSH_PER_SEC: f32 = 6.0;

/// Единая цель движения одного дрона на текущем тике (либо орбита, либо сближение к цели).
enum MoveGoal {
    Orbit {
        cx: f32,
        cy: f32,
        radius: f32,
        angular_speed: f32,
    },
    Approach {
        x: f32,
        y: f32,
        stop_dist: f32,
        target_building: Option<TargetSlot>,
    },
}

/// Данные одного дрона, выбравшего в этом тике движение по орбите `(owner_id, is_squad)`.
struct OrbitEntry {
    idx: usize,
    drone_id: u32,
    angle: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    angular_speed: f32,
    step: f32,
}

/// Продвигает всех живых дронов комнаты на шаг `dt_sec`.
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

    let mut flow_cache = FlowCache::new();
    let mut next_positions: Vec<(f32, f32)> = drones.iter().map(|d| (d.x, d.y)).collect();
    let mut orbit_groups: BTreeMap<(u32, bool), Vec<OrbitEntry>> = BTreeMap::new();

    for idx in 0..drones.len() {
        let mut drone_copy = drones[idx];
        if drone_copy.hp <= 0.0 {
            continue;
        }
        let Some(base) = bases.get(&drone_copy.owner_id) else {
            continue;
        };

        let spec = balance.drones.spec(drone_copy.kind);
        let tiers = ring_intruder_tiers(&drone_copy, base, balance);
        let speed_mult = if tiers > 0 {
            (1.0 - balance.drones.cross_ring_speed_step * (tiers as f32))
                .max(balance.drones.cross_ring_speed_floor)
        } else {
            1.0
        };
        let step = spec.speed * speed_mult * dt_sec;

        if drone_copy.state.is_squad()
            && !drone_copy.point_ready
            && let Some(OrderTarget::Point { x, y }) = base.squad.order.target()
            && (x - drone_copy.x).hypot(y - drone_copy.y) <= balance.drones.manual_arrive_radius
        {
            drone_copy.point_ready = true;
            drones[idx].point_ready = true;
        }

        let move_goal = pick_move_goal(
            &drone_copy,
            base,
            drones,
            bases,
            attractors,
            crystals,
            balance,
        );

        match move_goal {
            MoveGoal::Orbit {
                cx,
                cy,
                radius,
                angular_speed,
            } => {
                // Берём реальный текущий угол вокруг центра орбиты, чтобы дроны сами распределялись
                // по окружности вместо слипания по личному `orbit_angle`.
                let angle = (drone_copy.y - cy).atan2(drone_copy.x - cx);
                let key = (drone_copy.owner_id, drone_copy.state.is_squad());
                orbit_groups.entry(key).or_default().push(OrbitEntry {
                    idx,
                    drone_id: drone_copy.id,
                    angle,
                    cx,
                    cy,
                    radius,
                    angular_speed,
                    step,
                });
            }
            MoveGoal::Approach {
                x,
                y,
                stop_dist,
                target_building,
            } => {
                let drone = &mut drones[idx];
                next_positions[idx] = navigation::step_approach(
                    drone,
                    (x, y),
                    stop_dist,
                    target_building,
                    step,
                    bases,
                    &mut flow_cache,
                    balance,
                );
            }
        }
    }

    // Равномерное распределение дронов на каждой орбите:
    // - если группа сбилась в кучу (clump_strength > 0.15) — быстро раскрываем от anchor
    //   с сортировкой по обёрнутой разнице wrap_pi (без шва ±180°) и полом скорости 0.25x;
    // - иначе — плавная локальная доводка по зазорам до переднего и заднего соседа [0.45x; 1.55x].
    for group in orbit_groups.values_mut() {
        let n = group.len();
        if n == 1 {
            let entry = &group[0];
            next_positions[entry.idx] = step_orbit_at(
                (drones[entry.idx].x, drones[entry.idx].y),
                entry,
                1.0,
                dt_sec,
            );
            continue;
        }

        let (sum_sin, sum_cos) = group
            .iter()
            .fold((0.0_f32, 0.0_f32), |(ss, sc), e| (ss + e.angle.sin(), sc + e.angle.cos()));
        let clump_strength = sum_sin.hypot(sum_cos) / (n as f32);
        let ideal_gap = TAU / (n as f32);

        if clump_strength > 0.15 {
            let anchor = sum_sin.atan2(sum_cos);
            group.sort_by(|a, b| {
                wrap_pi(a.angle - anchor)
                    .total_cmp(&wrap_pi(b.angle - anchor))
                    .then_with(|| a.drone_id.cmp(&b.drone_id))
            });
            for i in 0..n {
                let ideal_angle = anchor + ((i as f32) - (n as f32 - 1.0) * 0.5) * ideal_gap;
                let err = wrap_pi(ideal_angle - group[i].angle);
                let speed_factor = (1.0 + 2.2 * err).clamp(0.25, 2.8);
                let entry = &group[i];
                next_positions[entry.idx] = step_orbit_at(
                    (drones[entry.idx].x, drones[entry.idx].y),
                    entry,
                    speed_factor,
                    dt_sec,
                );
            }
        } else {
            group.sort_by(|a, b| a.angle.total_cmp(&b.angle).then_with(|| a.drone_id.cmp(&b.drone_id)));
            for i in 0..n {
                let gap_ahead = (group[(i + 1) % n].angle - group[i].angle).rem_euclid(TAU);
                let gap_behind = (group[i].angle - group[(i + n - 1) % n].angle).rem_euclid(TAU);
                let diff = (gap_ahead - gap_behind).clamp(-ideal_gap, ideal_gap);
                let speed_factor = (1.0 + 0.8 * (diff / ideal_gap)).clamp(0.45, 1.55);
                let entry = &group[i];
                next_positions[entry.idx] = step_orbit_at(
                    (drones[entry.idx].x, drones[entry.idx].y),
                    entry,
                    speed_factor,
                    dt_sec,
                );
            }
        }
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

/// Наносит урон от давления колец живым дронам вне иммунной зоны базы.
/// Вынесено из `step_drones`, чтобы мутация `hp` не зависела от порядка обхода дронов.
pub(crate) fn step_ring_pressure(
    drones: &mut [Drone],
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 {
        return;
    }
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let Some(base) = bases.get(&d.owner_id) else {
            continue;
        };
        let tiers = ring_intruder_tiers(d, base, balance);
        if tiers > 0 {
            let dps = d.max_hp * balance.drones.cross_ring_dps_per_tier * (tiers as f32);
            d.hp = (d.hp - dps * dt_sec).max(0.0);
        }
    }
}

fn ring_intruder_tiers(drone: &Drone, base: &PlayerBase, balance: &BalanceConfig) -> u8 {
    let welzl = base.grid.welzl();
    let r_dock = arena::dock_radius(welzl.radius, balance);
    let in_dock = !drone.state.is_squad()
        || (drone.x - (base.x + welzl.x)).hypot(drone.y - (base.y + welzl.y)) <= r_dock;
    arena::drone_ring_tier_diff(
        drone.x,
        drone.y,
        base.grid.hq_level(),
        base.combat.shield.is_ring_pressure_immune(),
        in_dock,
        balance,
    )
}

/// Выбирает единую цель движения `MoveGoal` для дрона по его текущему приказу или роли гарнизона.
fn pick_move_goal(
    drone: &Drone,
    base: &PlayerBase,
    drones: &[Drone],
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    balance: &BalanceConfig,
) -> MoveGoal {
    let spec = balance.drones.spec(drone.kind);
    let squad_target = if drone.state.is_squad() {
        base.squad.order.target()
    } else {
        None
    };

    match squad_target {
        Some(OrderTarget::Point { x, y })
            if drone.point_ready
                || (x - drone.x).hypot(y - drone.y) <= balance.drones.manual_arrive_radius =>
        {
            if let Some(goal) = targeting::find_point_zone_goal(
                drone.owner_id,
                drone.x,
                drone.y,
                x,
                y,
                balance.drones.manual_arrive_radius,
                bases,
                drones,
                attractors,
                crystals,
                balance,
            ) {
                MoveGoal::Approach {
                    x: goal.x,
                    y: goal.y,
                    stop_dist: approach_stop_dist(drone.kind, spec.range, spec.radius, goal.radius),
                    target_building: goal.building,
                }
            } else {
                MoveGoal::Orbit {
                    cx: x,
                    cy: y,
                    radius: SQUAD_ORBIT_SINGLE_R,
                    angular_speed: SQUAD_ORBIT_RAD_PER_SEC,
                }
            }
        }
        Some(OrderTarget::Point { x, y }) => MoveGoal::Approach {
            x,
            y,
            stop_dist: 0.0,
            target_building: None,
        },
        Some(OrderTarget::Focus(StaticTargetRef::Building(ts))) => {
            if let Some(tb) = bases.get(&ts.owner_id)
                && let Some(b) = tb.grid.buildings().get(&ts.slot)
                && b.hp > 0.0
            {
                let (bx, by) = arena::slot_world_pos(tb.x, tb.y, ts.slot, balance.world.hex_size);
                let br = balance.buildings.spec(b.kind).radius;
                MoveGoal::Approach {
                    x: bx,
                    y: by,
                    stop_dist: approach_stop_dist(drone.kind, spec.range, spec.radius, br),
                    target_building: Some(ts),
                }
            } else {
                MoveGoal::Approach {
                    x: drone.x,
                    y: drone.y,
                    stop_dist: 0.0,
                    target_building: None,
                }
            }
        }
        Some(OrderTarget::Focus(StaticTargetRef::Attractor(id))) => {
            if let Some(a) = attractors.iter().find(|a| a.id == id && a.hp > 0.0) {
                MoveGoal::Approach {
                    x: a.x,
                    y: a.y,
                    stop_dist: approach_stop_dist(drone.kind, spec.range, spec.radius, a.radius),
                    target_building: None,
                }
            } else {
                MoveGoal::Approach {
                    x: drone.x,
                    y: drone.y,
                    stop_dist: 0.0,
                    target_building: None,
                }
            }
        }
        Some(OrderTarget::Focus(StaticTargetRef::Crystal(id))) => {
            if let Some(c) = crystals.iter().find(|c| c.id == id && c.hp > 0.0) {
                MoveGoal::Approach {
                    x: c.x,
                    y: c.y,
                    stop_dist: approach_stop_dist(drone.kind, spec.range, spec.radius, c.radius),
                    target_building: None,
                }
            } else {
                MoveGoal::Approach {
                    x: drone.x,
                    y: drone.y,
                    stop_dist: 0.0,
                    target_building: None,
                }
            }
        }
        None => {
            if let Some(goal) = targeting::find_garrison_goal(drone, base, drones, crystals, balance) {
                MoveGoal::Approach {
                    x: goal.x,
                    y: goal.y,
                    stop_dist: approach_stop_dist(drone.kind, spec.range, spec.radius, goal.radius),
                    target_building: None,
                }
            } else {
                let welzl = base.grid.welzl();
                MoveGoal::Orbit {
                    cx: base.x + welzl.x,
                    cy: base.y + welzl.y,
                    radius: welzl.radius + GARRISON_ORBIT_EXTRA,
                    angular_speed: GARRISON_ORBIT_RAD_PER_SEC,
                }
            }
        }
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

fn step_orbit_at(pos: (f32, f32), entry: &OrbitEntry, speed_factor: f32, dt_sec: f32) -> (f32, f32) {
    let next_angle = entry.angle + entry.angular_speed * speed_factor * dt_sec;
    let (sin_a, cos_a) = next_angle.sin_cos();
    let goal = (entry.cx + entry.radius * cos_a, entry.cy + entry.radius * sin_a);
    navigation::move_toward_stop(pos, goal, 0.0, entry.step)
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
            let min_dist = r_i + r_j;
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

/// Выталкивание дронов от живых модулей баз вплотную (`br + my_r`, `docs/architecture.md` §10).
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
                let min_dist = balance.buildings.spec(b.kind).radius + my_r;
                let (bx, by) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
                if let Some((nx, ny, _)) = arena::circle_overlap(d.x, d.y, bx, by, min_dist) {
                    d.x = bx + nx * min_dist;
                    d.y = by + ny * min_dist;
                }
            }
        }
    }
}

/// Нормализует угол в диапазон `[-PI, PI]` для безопасного сравнения и сортировки через шов `±180°`.
fn wrap_pi(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(TAU) - std::f32::consts::PI
}
