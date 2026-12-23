//! Руление дронов: 2 роли (`Garrison` / `Squad`), абсолютные приказы, обход препятствий,
//! тревога гарнизона (только по дронам), расталкивание и давление колец (`docs/architecture.md` §4, §8).

use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

use crate::arena;
use crate::config::BalanceConfig;
use crate::spatial::{QueryStamp, SpatialGrid, SpatialScratch};
use crate::targeting;
use stratio_types::{DroneKind, OrderTarget, StaticTargetRef, TargetSlot};
use crate::world::{Attractor, Crystal, Drone, PlayerBase};

use super::navigation::{self, FlowCache};

const GARRISON_ORBIT_EXTRA: f32 = 14.0;
const GARRISON_ORBIT_RAD_PER_SEC: f32 = 0.85;
const SQUAD_ORBIT_SINGLE_R: f32 = 52.0;
const SQUAD_ORBIT_RAD_PER_SEC: f32 = 1.15;
/// Повышенный потолок линейной скорости только при перестроении в орбите (на боевой `Approach` не влияет).
const ORBIT_REFORM_SPEED_MULT: f32 = 1.4;
/// Минимальный зазор между соседними эшелонами орбиты (пикселей).
const ORBIT_ECHELON_GAP: f32 = 8.0;
/// Минимальный зазор между соседними дронами внутри одного кольца (пикселей).
const ORBIT_CROWD_GAP: f32 = 8.0;
/// Порог радиальной ошибки, выше которого дрон заходит на кольцо по прямой.
const ORBIT_DIRECT_RADIAL_ERR: f32 = 28.0;
/// Порог угловой ошибки (рад), выше которого дрон перелетает в слот по прямой.
const ORBIT_DIRECT_ANG_ERR: f32 = 0.78;
/// Коэффициент подтягивания угловой скорости к своему слоту в полярном режиме.
const ORBIT_POLAR_GAIN: f32 = 2.2;
/// Нижний множитель базовой угловой скорости (дрон всегда движется вперёд).
const ORBIT_POLAR_MIN_OMEGA_MULT: f32 = 0.35;
/// Верхний множитель базовой угловой скорости при догоне слота.
const ORBIT_POLAR_MAX_OMEGA_MULT: f32 = 1.65;
/// Максимальный множитель шага дрона за тик в полярном режиме.
const ORBIT_POLAR_MAX_STEP_MULT: f32 = 1.15;
/// Максимальная доля шага дрона за тик, доступная на радиальную коррекцию в строю.
const ORBIT_POLAR_RADIAL_STEP_MULT: f32 = 0.65;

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
    drone_radius: f32,
    angle: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    angular_speed: f32,
    step: f32,
}

/// Продвигает всех живых дронов комнаты на шаг `dt_sec`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_drones(
    drones: &mut [Drone],
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    scratch: &mut SpatialScratch,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || drones.is_empty() {
        return;
    }

    scratch.drones.clear();
    for (idx, d) in drones.iter().enumerate() {
        if d.hp > 0.0 {
            scratch
                .drones
                .insert(idx, d.x, d.y, balance.drones.spec(d.kind).radius);
        }
    }
    scratch.crystals.clear();
    for (idx, c) in crystals.iter().enumerate() {
        if c.hp > 0.0 {
            scratch.crystals.insert(idx, c.x, c.y, c.radius);
        }
    }

    let mut flow_cache = FlowCache::new();
    let mut next_positions: Vec<(f32, f32)> = drones.iter().map(|d| (d.x, d.y)).collect();
    let mut orbit_groups: BTreeMap<(u32, bool, u8), Vec<OrbitEntry>> = BTreeMap::new();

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
            &scratch.drones,
            &scratch.crystals,
            &mut scratch.stamp,
            &mut scratch.query_buf,
            &mut scratch.ally_buf,
            balance,
        );

        match move_goal {
            MoveGoal::Orbit {
                cx,
                cy,
                radius,
                angular_speed,
            } => {
                let angle = (drone_copy.y - cy).atan2(drone_copy.x - cx);
                let key = (
                    drone_copy.owner_id,
                    drone_copy.state.is_squad(),
                    echelon_rank(drone_copy.kind),
                );
                orbit_groups.entry(key).or_default().push(OrbitEntry {
                    idx,
                    drone_id: drone_copy.id,
                    drone_radius: spec.radius,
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

    step_orbit_groups(&mut orbit_groups, drones, &mut next_positions, dt_sec);

    for (drone, (nx, ny)) in drones.iter_mut().zip(next_positions) {
        drone.x = nx;
        drone.y = ny;
    }
}

/// Порядок орбитальных эшелонов от внутреннего (самого медленного) к внешнему (самому быстрому).
fn echelon_rank(kind: DroneKind) -> u8 {
    match kind {
        DroneKind::Titan => 0,
        DroneKind::Shooter => 1,
        DroneKind::Raider => 2,
    }
}

/// Продвигает все орбитальные группы с авторасширением радиуса и эшелонированием по `(owner_id, is_squad)`.
fn step_orbit_groups(
    orbit_groups: &mut BTreeMap<(u32, bool, u8), Vec<OrbitEntry>>,
    drones: &[Drone],
    next_positions: &mut [(f32, f32)],
    dt_sec: f32,
) {
    // Предыдущий эшелон той же орбиты: `(owner_id, is_squad, prev_eff_r, prev_drone_r)`.
    let mut prev_echelon: Option<(u32, bool, f32, f32)> = None;

    for (&(owner_id, is_squad, _rank), group) in orbit_groups.iter_mut() {
        let n = group.len();
        if n == 0 {
            continue;
        }
        let drone_r = group[0].drone_radius;
        let ref_radius = group[0].radius;
        let ref_angular_speed = group[0].angular_speed;
        let crowd_min_r = (n as f32) * (2.0 * drone_r + ORBIT_CROWD_GAP) / TAU;
        let mut eff_r = ref_radius.max(crowd_min_r);
        if let Some((prev_owner, prev_squad, prev_r, prev_drone_r)) = prev_echelon
            && prev_owner == owner_id
            && prev_squad == is_squad
        {
            eff_r = eff_r.max(prev_r + prev_drone_r + drone_r + ORBIT_ECHELON_GAP);
        }
        prev_echelon = Some((owner_id, is_squad, eff_r, drone_r));

        group.sort_by(|a, b| a.angle.total_cmp(&b.angle).then_with(|| a.drone_id.cmp(&b.drone_id)));
        let min_linear_speed = group
            .iter()
            .map(|e| e.step / dt_sec)
            .fold(f32::INFINITY, f32::min);
        let max_linear_omega = min_linear_speed / eff_r.max(1.0);
        // Множитель `0.85` оставляет запас скорости на догонку слота даже на большой базе.
        let base_omega = ref_angular_speed
            .min(max_linear_omega * 0.85)
            .max(0.15);

        let step_angle = TAU / (n as f32);
        let mut sum_cos = 0.0f32;
        let mut sum_sin = 0.0f32;
        for (i, entry) in group.iter().enumerate() {
            let (sin_d, cos_d) = (entry.angle - (i as f32) * step_angle).sin_cos();
            sum_cos += cos_d;
            sum_sin += sin_d;
        }
        let anchor_phase = if sum_cos.hypot(sum_sin) > 1e-4 {
            sum_sin.atan2(sum_cos)
        } else {
            group[0].angle
        };

        for (i, entry) in group.iter().enumerate() {
            let slot_angle = wrap_pi(anchor_phase + (i as f32) * step_angle);
            next_positions[entry.idx] = step_orbit_entry(
                &drones[entry.idx],
                entry,
                slot_angle,
                eff_r,
                base_omega,
                max_linear_omega,
                dt_sec,
            );
        }
    }
}

/// Гибридный шаг одного дрона на орбите: прямой заход с упреждением при большой ошибке,
/// иначе плавное полярное перестроение строго вперёд по кругу.
fn step_orbit_entry(
    d: &Drone,
    entry: &OrbitEntry,
    slot_angle: f32,
    eff_r: f32,
    base_omega: f32,
    max_linear_omega: f32,
    dt_sec: f32,
) -> (f32, f32) {
    let err = wrap_pi(slot_angle - entry.angle);
    let cur_r = (d.x - entry.cx).hypot(d.y - entry.cy);
    let dr = eff_r - cur_r;
    let radial_err = dr.abs();

    if radial_err > ORBIT_DIRECT_RADIAL_ERR || err.abs() > ORBIT_DIRECT_ANG_ERR {
        let lead_angle = wrap_pi(slot_angle + base_omega * dt_sec);
        let (sin_a, cos_a) = lead_angle.sin_cos();
        let goal = (entry.cx + eff_r * cos_a, entry.cy + eff_r * sin_a);
        return navigation::move_toward_stop(
            (d.x, d.y),
            goal,
            0.0,
            entry.step * ORBIT_REFORM_SPEED_MULT,
        );
    }

    let min_omega = base_omega * ORBIT_POLAR_MIN_OMEGA_MULT;
    let max_omega = (base_omega * ORBIT_POLAR_MAX_OMEGA_MULT)
        .min(max_linear_omega * ORBIT_POLAR_MAX_STEP_MULT)
        .max(min_omega);
    let omega = (base_omega + err * ORBIT_POLAR_GAIN).clamp(min_omega, max_omega);
    let eff_arc_r = cur_r.max(eff_r * 0.5);
    let mut radial_step = dr.signum() * radial_err.min(entry.step * ORBIT_POLAR_RADIAL_STEP_MULT);
    let mut arc_step = omega * eff_arc_r * dt_sec;
    let max_step = entry.step * ORBIT_POLAR_MAX_STEP_MULT;
    let total = radial_step.hypot(arc_step);
    if total > max_step && total > 1e-5 {
        let scale = max_step / total;
        radial_step *= scale;
        arc_step *= scale;
    }

    let next_r = (cur_r + radial_step).max(6.0);
    let next_angle = wrap_pi(entry.angle + arc_step / eff_arc_r);
    let (sin_a, cos_a) = next_angle.sin_cos();
    (entry.cx + next_r * cos_a, entry.cy + next_r * sin_a)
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
#[allow(clippy::too_many_arguments)]
fn pick_move_goal(
    drone: &Drone,
    base: &PlayerBase,
    drones: &[Drone],
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    drone_grid: &SpatialGrid<usize>,
    crystal_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    ally_buf: &mut Vec<usize>,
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
                targeting::TargetPolicy::for_drone(drone.kind),
                bases,
                drones,
                attractors,
                crystals,
                drone_grid,
                crystal_grid,
                stamp,
                query_buf,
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
            if let Some(goal) = targeting::find_garrison_goal(
                drone,
                base,
                drones,
                crystals,
                drone_grid,
                crystal_grid,
                stamp,
                query_buf,
                ally_buf,
                balance,
            ) {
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

/// Нормализует произвольный угол в радианах в диапазон `[-PI, PI]`.
fn wrap_pi(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}
