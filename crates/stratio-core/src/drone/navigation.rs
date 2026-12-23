//! Навигация дронов: сближение до `stop_dist`, обход мешающих чужих зданий по локальной гекс-сетке
//! базы (кэшируемый обратный BFS / flow field + string-pulling) и пробитие замурованной цели (`docs/architecture.md` §8).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::arena;
use crate::building;
use crate::config::BalanceConfig;
use crate::grid::{self};
use stratio_types::AxialCoord;
use crate::targeting;
use stratio_types::{DroneKind, TargetSlot};
use crate::world::{Drone, PlayerBase};

/// Дистанция проверки препятствий вперёд вдоль траектории (не дальше самой точки остановки).
const OBSTACLE_LOOKAHEAD: f32 = 360.0;
const ORIGIN: AxialCoord = AxialCoord { q: 0, r: 0 };

/// Эфемерный кэш обратного BFS (flow field) на один тик по ключу `(base_id, goal_hex)`.
pub(super) type FlowCache = BTreeMap<(u32, AxialCoord), FlowField>;

pub(super) struct FlowField {
    next_hop: BTreeMap<AxialCoord, AxialCoord>,
    blocked: BTreeSet<AxialCoord>,
    search_r: i32,
}

/// Общий контекст навигации для одного дрона.
#[derive(Clone, Copy)]
struct NavCtx<'a> {
    owner_id: u32,
    drone_r: f32,
    bases: &'a BTreeMap<u32, PlayerBase>,
    balance: &'a BalanceConfig,
}

/// Делает один шаг к цели `goal` с остановкой на `stop_dist`.
#[allow(clippy::too_many_arguments)]
pub(super) fn step_approach(
    drone: &Drone,
    goal: (f32, f32),
    stop_dist: f32,
    target_building: Option<TargetSlot>,
    step: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    flow_cache: &mut FlowCache,
    balance: &BalanceConfig,
) -> (f32, f32) {
    let from = (drone.x, drone.y);
    let (dx, dy) = (goal.0 - from.0, goal.1 - from.1);
    let dist = dx.hypot(dy);

    if dist <= stop_dist + 1e-3 || dist < 1e-4 {
        return from;
    }

    let remaining = (dist - stop_dist).max(0.0);
    let hq_level = bases.get(&drone.owner_id).map_or(1, |b| b.grid.hq_level());
    let forbidden_r = arena::drone_ring_avoid_radius(hq_level, balance);
    let (dir_x, dir_y) = arena::ring_avoid_step_direction(from.0, from.1, goal.0, goal.1, forbidden_r);

    let lookahead = remaining.min(OBSTACLE_LOOKAHEAD);
    let probe = (from.0 + dir_x * lookahead, from.1 + dir_y * lookahead);
    let ctx = NavCtx {
        owner_id: drone.owner_id,
        drone_r: balance.drones.spec(drone.kind).radius,
        bases,
        balance,
    };

    let ignore_hex = target_building.map(|ts| (ts.owner_id, ts.slot.coord()));
    if let Some(blocking) = blocking_base(ctx, from, probe, ignore_hex) {
        let is_target_base =
            drone.kind != DroneKind::Shooter && target_building.is_some_and(|ts| ts.owner_id == blocking.id);
        let goal_hex = is_target_base.then(|| target_building.unwrap().slot.coord());
        let stop_point = if stop_dist > 0.0 {
            (goal.0 - (dx / dist) * stop_dist, goal.1 - (dy / dist) * stop_dist)
        } else {
            goal
        };
        let detour_to = if is_target_base {
            goal
        } else {
            detour_exit_point(from, stop_point, blocking, forbidden_r)
        };
        if let Some(wp) = find_hex_detour(ctx, from, detour_to, blocking, goal_hex, flow_cache) {
            return move_toward_stop(from, wp, 0.0, step);
        }
        if is_target_base
            && let Some(ts) = target_building
            && let Some(blocker) =
                targeting::first_hit_building_on_ray(from.0, from.1, blocking, ts.slot, balance)
        {
            let bpos = arena::slot_world_pos(blocking.x, blocking.y, blocker, balance.world.hex_size);
            return move_toward_stop(from, bpos, 0.0, step);
        }
    }

    let travel = step.min(remaining);
    (from.0 + dir_x * travel, from.1 + dir_y * travel)
}

/// Двигает точку `from` по прямой к `goal` с остановкой на `stop_dist`.
pub(super) fn move_toward_stop(
    from: (f32, f32),
    goal: (f32, f32),
    stop_dist: f32,
    max_step: f32,
) -> (f32, f32) {
    let (dx, dy) = (goal.0 - from.0, goal.1 - from.1);
    let dist = dx.hypot(dy);
    if dist <= stop_dist + 1e-3 || dist < 1e-4 {
        return from;
    }
    let step = max_step.min(dist - stop_dist);
    (from.0 + (dx / dist) * step, from.1 + (dy / dist) * step)
}

/// Точка выхода за промежуточную базу `blocking` вдоль маршрута к `goal`.
fn detour_exit_point(
    from: (f32, f32),
    goal: (f32, f32),
    blocking: &PlayerBase,
    forbidden_r: f32,
) -> (f32, f32) {
    let dist = (goal.0 - from.0).hypot(goal.1 - from.1);
    if dist <= OBSTACLE_LOOKAHEAD {
        return goal;
    }
    let welzl = blocking.grid.welzl();
    let base_dist = (blocking.x + welzl.x - from.0).hypot(blocking.y + welzl.y - from.1);
    let exit_dist = dist.min(base_dist + welzl.radius + 120.0);
    let (dx, dy) = arena::ring_avoid_step_direction(from.0, from.1, goal.0, goal.1, forbidden_r);
    (from.0 + dx * exit_dist, from.1 + dy * exit_dist)
}

/// Находит ближайшую к `from` чужую базу, чьи здания пересекают отрезок `from -> to`.
fn blocking_base<'a>(
    ctx: NavCtx<'a>,
    from: (f32, f32),
    to: (f32, f32),
    ignore_hex: Option<(u32, AxialCoord)>,
) -> Option<&'a PlayerBase> {
    ctx.bases
        .values()
        .filter(|b| b.id != ctx.owner_id)
        .filter_map(|base| {
            let skip = ignore_hex.and_then(|(id, coord)| (id == base.id).then_some(coord));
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
    skip_coord: Option<AxialCoord>,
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
        .filter(|&(&slot, b)| b.hp > 0.0 && skip_coord != Some(slot.coord()))
        .filter_map(|(&slot, b)| {
            let obs_r = ctx.balance.buildings.spec(b.kind).radius + ctx.drone_r + 1.5;
            let (cx, cy) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
            targeting::segment_hits_circle(from.0, from.1, to.0, to.1, cx, cy, obs_r)
                .then_some((cx - from.0).powi(2) + (cy - from.1).powi(2))
        })
        .min_by(f32::total_cmp)
}

/// Строит кратчайший обход вокруг зданий `base` через кэшируемый обратный BFS (flow field) + string-pulling.
/// Возвращает `None`, если `goal_hex_opt` полностью замурован со всех сторон.
fn find_hex_detour(
    ctx: NavCtx<'_>,
    from: (f32, f32),
    to: (f32, f32),
    base: &PlayerBase,
    goal_hex_opt: Option<AxialCoord>,
    flow_cache: &mut FlowCache,
) -> Option<(f32, f32)> {
    let hex_size = ctx.balance.world.hex_size;
    let goal_hex = goal_hex_opt.unwrap_or_else(|| {
        let (blocked, search_r) = collect_blocked_hexes(base, None);
        snap_passable_hex((to.0 - base.x, to.1 - base.y), search_r, &blocked, hex_size)
    });

    let field = flow_cache
        .entry((base.id, goal_hex))
        .or_insert_with(|| build_flow_field(base, goal_hex));

    let start_hex = snap_passable_hex(
        (from.0 - base.x, from.1 - base.y),
        field.search_r,
        &field.blocked,
        hex_size,
    );
    if start_hex == goal_hex {
        return Some(to);
    }
    if !field.next_hop.contains_key(&start_hex) {
        return None;
    }

    if base_hit_dist_sq(ctx, base, from, to, goal_hex_opt).is_none() {
        return Some(to);
    }

    let mut path = Vec::new();
    let mut cur = start_hex;
    for _ in 0..=field.next_hop.len() {
        if cur == goal_hex {
            break;
        }
        let next = field.next_hop[&cur];
        path.push(next);
        if next == cur {
            break;
        }
        cur = next;
    }

    for &hex in path.iter().rev() {
        let (lx, ly) = grid::axial_to_pixel(hex, hex_size);
        let wp = (base.x + lx, base.y + ly);
        if base_hit_dist_sq(ctx, base, from, wp, goal_hex_opt).is_none() {
            return Some(wp);
        }
    }
    path.first().map(|&hex| {
        let (lx, ly) = grid::axial_to_pixel(hex, hex_size);
        (base.x + lx, base.y + ly)
    })
}

fn collect_blocked_hexes(
    base: &PlayerBase,
    allow_hex: Option<AxialCoord>,
) -> (BTreeSet<AxialCoord>, i32) {
    let mut blocked = BTreeSet::new();
    let mut max_hex_r = 1;
    for (&slot, b) in base.grid.buildings() {
        if b.hp > 0.0 {
            let coord = slot.coord();
            max_hex_r = max_hex_r.max(grid::hex_distance(ORIGIN, coord));
            if allow_hex != Some(coord) {
                blocked.insert(coord);
            }
        }
    }
    (blocked, max_hex_r + 1)
}

fn build_flow_field(base: &PlayerBase, goal_hex: AxialCoord) -> FlowField {
    let (blocked, search_r) = collect_blocked_hexes(base, Some(goal_hex));
    let mut next_hop = BTreeMap::from([(goal_hex, goal_hex)]);
    let mut queue = VecDeque::from([goal_hex]);
    while let Some(cur) = queue.pop_front() {
        for (dq, dr) in building::HEX_EDGE_OFFSETS {
            let prev = AxialCoord {
                q: cur.q + dq,
                r: cur.r + dr,
            };
            if grid::hex_distance(ORIGIN, prev) <= search_r
                && !next_hop.contains_key(&prev)
                && !blocked.contains(&prev)
            {
                next_hop.insert(prev, cur);
                queue.push_back(prev);
            }
        }
    }
    FlowField {
        next_hop,
        blocked,
        search_r,
    }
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
