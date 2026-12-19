//! Навигация дронов: обход мешающих чужих зданий по локальной гекс-сетке базы,
//! поиск угла чистого LoS для Стрелка и выбор преграждающего здания при закрытом пути (`docs/architecture.md` §8).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f32::consts::TAU;

use crate::arena;
use crate::building;
use crate::config::BalanceConfig;
use crate::grid::{self, AxialCoord};
use crate::targeting;
use crate::types::{DroneKind, SlotId};
use crate::world::{Drone, PlayerBase};

/// Число углов (каждые 30°), по которым Стрелок ищет точку с чистым LoS вокруг целевого здания.
const SHOOTER_VANTAGE_SAMPLES: usize = 12;
/// Дистанция проверки препятствий вперёд вдоль полярной дуги (чтобы далёкие базы в центре не срывали дугу).
const OBSTACLE_LOOKAHEAD: f32 = 360.0;
/// Запас сверх `stop_dist`, после которого свободный перелёт идёт по полярной дуге колец.
const POLAR_ARC_MIN_DIST: f32 = 260.0;
const ORIGIN: AxialCoord = AxialCoord { q: 0, r: 0 };

/// Общий контекст навигации для одного дрона.
#[derive(Clone, Copy)]
struct NavCtx<'a> {
    owner_id: u32,
    drone_r: f32,
    bases: &'a BTreeMap<u32, PlayerBase>,
    balance: &'a BalanceConfig,
}

/// Делает один шаг к точке или Аттрактору `goal`, огибая мешающие чужие здания.
pub(super) fn steer_to_point(
    drone: &Drone,
    goal: (f32, f32),
    stop_dist: f32,
    step: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> (f32, f32) {
    let ctx = NavCtx {
        owner_id: drone.owner_id,
        drone_r: balance.drones.spec(drone.kind).radius,
        bases,
        balance,
    };
    let from = (drone.x, drone.y);
    let probe = nav_probe(from, goal);
    if let Some(blocking) = blocking_base(ctx, from, probe, None) {
        let detour_to = detour_exit_point(from, goal, blocking);
        if let Some(wp) = find_hex_detour(ctx, from, detour_to, blocking, None) {
            return move_toward_stop(from, wp, 0.0, step);
        }
    }
    step_free(from, goal, stop_dist, step)
}

/// Делает один шаг к целевому модулю `(target_base, target_slot)`:
/// - Стрелок облетает базу до ближайшего угла с чистым LoS на `0.85 * range`, либо бьёт преграду на луче.
/// - Рейдер/Титан огибает мешающие здания по кратчайшему пути на гекс-сетке, либо бьёт преграду на отрезке.
pub(super) fn steer_to_building(
    drone: &Drone,
    target_base: &PlayerBase,
    target_slot: SlotId,
    step: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> (f32, f32) {
    let spec = balance.drones.spec(drone.kind);
    let ctx = NavCtx { owner_id: drone.owner_id, drone_r: spec.radius, bases, balance };
    let from = (drone.x, drone.y);
    let goal = arena::slot_world_pos(target_base.x, target_base.y, target_slot, balance.world.hex_size);

    if drone.kind == DroneKind::Shooter {
        return steer_shooter_to_building(ctx, drone, target_base, target_slot, goal, spec.range * 0.85, step);
    }

    let ignore = Some((target_base.id, target_slot));
    let probe = nav_probe(from, goal);
    if let Some(blocking) = blocking_base(ctx, from, probe, ignore) {
        let is_target_base = blocking.id == target_base.id;
        let goal_slot = is_target_base.then_some(target_slot);
        let detour_to = if is_target_base { goal } else { detour_exit_point(from, goal, blocking) };
        if let Some(wp) = find_hex_detour(ctx, from, detour_to, blocking, goal_slot) {
            return move_toward_stop(from, wp, 0.0, step);
        }
        // Свободного прохода нет (цель замурована) — атакуем первое преграждающее здание на луче.
        if is_target_base
            && let Some(blocker) =
                targeting::first_hit_building_on_ray(from.0, from.1, target_base, target_slot, balance)
        {
            let bpos = arena::slot_world_pos(target_base.x, target_base.y, blocker, balance.world.hex_size);
            return move_toward_stop(from, bpos, 0.0, step);
        }
    }

    step_free(from, goal, 0.0, step)
}

/// Двигает точку `from` по прямой к `goal` с остановкой на `stop_dist`.
pub(super) fn move_toward_stop(from: (f32, f32), goal: (f32, f32), stop_dist: f32, max_step: f32) -> (f32, f32) {
    let (dx, dy) = (goal.0 - from.0, goal.1 - from.1);
    let dist = dx.hypot(dy);
    if dist <= stop_dist + 1e-3 || dist < 1e-4 {
        return from;
    }
    let step = max_step.min(dist - stop_dist);
    (from.0 + (dx / dist) * step, from.1 + (dy / dist) * step)
}

fn steer_shooter_to_building(
    ctx: NavCtx<'_>,
    drone: &Drone,
    target_base: &PlayerBase,
    target_slot: SlotId,
    goal: (f32, f32),
    shoot_dist: f32,
    step: f32,
) -> (f32, f32) {
    let has_los = |p: (f32, f32)| {
        targeting::first_hit_building_on_ray(p.0, p.1, target_base, target_slot, ctx.balance)
            == Some(target_slot)
    };
    if has_los((drone.x, drone.y)) {
        return steer_to_point(drone, goal, shoot_dist, step, ctx.bases, ctx.balance);
    }

    // Ищем ближайшую свободную точку на окружности `shoot_dist`, откуда открывается чистый LoS.
    let max_r = (ctx.balance.world.map_radius - ctx.drone_r).max(1.0);
    let best = (0..SHOOTER_VANTAGE_SAMPLES)
        .map(|i| {
            let a = (i as f32) * (TAU / SHOOTER_VANTAGE_SAMPLES as f32);
            (goal.0 + shoot_dist * a.cos(), goal.1 + shoot_dist * a.sin())
        })
        .filter(|&v| v.0.hypot(v.1) <= max_r && has_los(v) && blocking_base(ctx, v, v, None).is_none())
        .min_by(|a, b| {
            let da = (a.0 - drone.x).hypot(a.1 - drone.y);
            let db = (b.0 - drone.x).hypot(b.1 - drone.y);
            da.total_cmp(&db)
        });

    match best {
        Some(v) => steer_to_point(drone, v, 0.0, step, ctx.bases, ctx.balance),
        None => steer_to_point(drone, goal, shoot_dist, step, ctx.bases, ctx.balance),
    }
}

fn step_free(from: (f32, f32), goal: (f32, f32), stop_dist: f32, step: f32) -> (f32, f32) {
    let dist = (goal.0 - from.0).hypot(goal.1 - from.1);
    if dist <= stop_dist + 1e-3 || dist < 1e-4 {
        return from;
    }
    if dist > stop_dist + POLAR_ARC_MIN_DIST {
        let (dir_x, dir_y) = arena::polar_step_direction(from.0, from.1, goal.0, goal.1);
        let travel = step.min(dist - stop_dist);
        (from.0 + dir_x * travel, from.1 + dir_y * travel)
    } else {
        move_toward_stop(from, goal, stop_dist, step)
    }
}

/// Конец локального луча проверки препятствий вдоль полярной дуги (не дальше `OBSTACLE_LOOKAHEAD`).
fn nav_probe(from: (f32, f32), goal: (f32, f32)) -> (f32, f32) {
    let dist = (goal.0 - from.0).hypot(goal.1 - from.1);
    if dist <= OBSTACLE_LOOKAHEAD {
        return goal;
    }
    let (dx, dy) = arena::polar_step_direction(from.0, from.1, goal.0, goal.1);
    (from.0 + dx * OBSTACLE_LOOKAHEAD, from.1 + dy * OBSTACLE_LOOKAHEAD)
}

/// Точка выхода за промежуточную базу `blocking` вдоль полярной дуги к `goal`.
fn detour_exit_point(from: (f32, f32), goal: (f32, f32), blocking: &PlayerBase) -> (f32, f32) {
    let dist = (goal.0 - from.0).hypot(goal.1 - from.1);
    if dist <= OBSTACLE_LOOKAHEAD {
        return goal;
    }
    let welzl = blocking.grid.welzl();
    let base_dist = (blocking.x + welzl.x - from.0).hypot(blocking.y + welzl.y - from.1);
    let exit_dist = dist.min(base_dist + welzl.radius + 120.0);
    let (dx, dy) = arena::polar_step_direction(from.0, from.1, goal.0, goal.1);
    (from.0 + dx * exit_dist, from.1 + dy * exit_dist)
}

/// Находит ближайшую к `from` чужую базу, чьи здания пересекают отрезок `from -> to`.
fn blocking_base<'a>(
    ctx: NavCtx<'a>,
    from: (f32, f32),
    to: (f32, f32),
    ignore: Option<(u32, SlotId)>,
) -> Option<&'a PlayerBase> {
    ctx.bases
        .values()
        .filter(|b| b.id != ctx.owner_id)
        .filter_map(|base| {
            let skip = ignore.and_then(|(id, slot)| (id == base.id).then_some(slot));
            base_hit_dist_sq(ctx, base, from, to, skip).map(|d_sq| (base, d_sq))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(base, _)| base)
}

fn base_hit_dist_sq(
    ctx: NavCtx<'_>,
    base: &PlayerBase,
    from: (f32, f32),
    to: (f32, f32),
    skip_slot: Option<SlotId>,
) -> Option<f32> {
    let welzl = base.grid.welzl();
    let broad_r = welzl.radius + ctx.drone_r + 36.0;
    if !targeting::segment_hits_circle(from.0, from.1, to.0, to.1, base.x + welzl.x, base.y + welzl.y, broad_r) {
        return None;
    }
    let hex_size = ctx.balance.world.hex_size;
    base.grid
        .buildings()
        .iter()
        .filter(|&(&slot, b)| b.hp > 0.0 && skip_slot != Some(slot))
        .filter_map(|(&slot, b)| {
            let obs_r = ctx.balance.buildings.spec(b.kind).radius + ctx.drone_r + 1.5;
            let (cx, cy) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
            targeting::segment_hits_circle(from.0, from.1, to.0, to.1, cx, cy, obs_r)
                .then_some((cx - from.0).powi(2) + (cy - from.1).powi(2))
        })
        .min_by(f32::total_cmp)
}

/// Строит кратчайший обход вокруг зданий `base` (BFS по гекс-сетке + string-pulling).
/// Возвращает `None`, если `goal_slot` полностью замурован со всех сторон.
fn find_hex_detour(
    ctx: NavCtx<'_>,
    from: (f32, f32),
    to: (f32, f32),
    base: &PlayerBase,
    goal_slot: Option<SlotId>,
) -> Option<(f32, f32)> {
    let hex_size = ctx.balance.world.hex_size;
    let goal_hex_opt = goal_slot.map(|s| s.coord());
    let mut blocked = BTreeSet::new();
    let mut max_hex_r = 1;
    for (&slot, b) in base.grid.buildings() {
        if b.hp > 0.0 {
            let coord = slot.coord();
            max_hex_r = max_hex_r.max(grid::hex_distance(ORIGIN, coord));
            if goal_hex_opt != Some(coord) {
                blocked.insert(coord);
            }
        }
    }
    // Внешнее кольцо `search_r = max_hex_r + 1` гарантированно свободно от всех зданий базы.
    let search_r = max_hex_r + 1;
    let start_hex = snap_passable_hex((from.0 - base.x, from.1 - base.y), search_r, &blocked, hex_size);
    let goal_hex = goal_hex_opt
        .unwrap_or_else(|| snap_passable_hex((to.0 - base.x, to.1 - base.y), search_r, &blocked, hex_size));
    if start_hex == goal_hex {
        return Some(to);
    }

    let mut parent = BTreeMap::from([(start_hex, start_hex)]);
    let mut queue = VecDeque::from([start_hex]);
    while let Some(cur) = queue.pop_front() {
        if cur == goal_hex {
            break;
        }
        for (dq, dr) in building::HEX_EDGE_OFFSETS {
            let next = AxialCoord { q: cur.q + dq, r: cur.r + dr };
            if grid::hex_distance(ORIGIN, next) <= search_r
                && !parent.contains_key(&next)
                && (next == goal_hex || !blocked.contains(&next))
            {
                parent.insert(next, cur);
                queue.push_back(next);
            }
        }
    }
    if !parent.contains_key(&goal_hex) {
        return None;
    }

    // String-pulling: идём с конца маршрута к старту и берём самую дальнюю напрямую видимую точку.
    if base_hit_dist_sq(ctx, base, from, to, goal_slot).is_none() {
        return Some(to);
    }
    let mut cur = goal_hex;
    let mut next_after_start = goal_hex;
    let mut best_visible = None;
    while cur != start_hex {
        let (lx, ly) = grid::axial_to_pixel(cur, hex_size);
        let wp = (base.x + lx, base.y + ly);
        if best_visible.is_none() && base_hit_dist_sq(ctx, base, from, wp, goal_slot).is_none() {
            best_visible = Some(wp);
        }
        let prev = parent[&cur];
        if prev == start_hex {
            next_after_start = cur;
        }
        cur = prev;
    }
    best_visible.or_else(|| {
        let (lx, ly) = grid::axial_to_pixel(next_after_start, hex_size);
        Some((base.x + lx, base.y + ly))
    })
}

/// Проецирует локальную точку `local` на ближайший свободный гекс в пределах `search_r`.
fn snap_passable_hex(local: (f32, f32), search_r: i32, blocked: &BTreeSet<AxialCoord>, hex_size: f32) -> AxialCoord {
    let direct = grid::pixel_to_axial(local.0, local.1, hex_size);
    if grid::hex_distance(ORIGIN, direct) <= search_r {
        if !blocked.contains(&direct) {
            return direct;
        }
        if let Some(free) = building::HEX_EDGE_OFFSETS
            .into_iter()
            .map(|(dq, dr)| AxialCoord { q: direct.q + dq, r: direct.r + dr })
            .filter(|&h| grid::hex_distance(ORIGIN, h) <= search_r && !blocked.contains(&h))
            .min_by(|&a, &b| {
                let (ax, ay) = grid::axial_to_pixel(a, hex_size);
                let (bx, by) = grid::axial_to_pixel(b, hex_size);
                ((ax - local.0).powi(2) + (ay - local.1).powi(2))
                    .total_cmp(&((bx - local.0).powi(2) + (by - local.1).powi(2)))
            })
        {
            return free;
        }
    }
    let (dx, dy) = arena::safe_unit_dir(local.0, local.1, local.0.hypot(local.1));
    let ring_r = (search_r as f32) * hex_size * 1.5;
    let mut h = grid::pixel_to_axial(dx * ring_r, dy * ring_r, hex_size);
    while grid::hex_distance(ORIGIN, h) > search_r {
        h.q -= h.q.signum();
        h.r -= h.r.signum();
    }
    h
}
