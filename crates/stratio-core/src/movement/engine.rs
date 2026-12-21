//! Движение баз на Движках (полярная дуга), гравитация 3 колец, скольжение дисками и перенос патруля.
//! Опирается на docs/architecture.md §4, §7 и §8.
//!
//! Порядок шагов внутри тика гарантирует пространственные инварианты:
//! 1) `Teleporting` / `Order` (полярная дуга; при `Focus` — без заезда глубже касания дисков);
//! 2) мягкое выталкивание дисками без зазоров (заряжающие телепорт базы заякорены);
//! 3) гравитация колец и финальный кламп к `map_radius`;
//! 4) один проход переноса гарнизонных дронов в `R_dock` и выталкивания кристаллов.

use std::collections::BTreeMap;

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid::Circle;
use stratio_types::{BuildingKind, OrderTarget, StaticTargetRef};
use crate::world::{Attractor, BaseMotion, Crystal, Drone, DroneState, PlayerBase};

use super::{push, teleport};

/// Порог прибытия базы к цели `Point` (px).
const BASE_ARRIVE_EPS_PX: f32 = 2.0;
/// Запас сверх `welzl_r`, чтобы орбита гарнизона (`welzl_r + 14`) не залезала в нижнее кольцо.
const GARRISON_BORDER_PAD_PX: f32 = 30.0;

/// Зажимает целевую точку движения базы в допустимых границах её кольца и арены.
pub(crate) fn clamp_base_target(
    x: f32,
    y: f32,
    hq_level: u8,
    welzl: Circle,
    balance: &BalanceConfig,
) -> (f32, f32) {
    let min_r = min_ring_target_radius(hq_level, welzl, balance);
    let max_r = (balance.world.map_radius - arena::zone_radius(hq_level, balance)).max(min_r + 1.0);
    let r = x.hypot(y);
    if r < min_r {
        let (dx, dy) = arena::safe_unit_dir(x, y, r);
        (dx * min_r, dy * min_r)
    } else {
        arena::clamp_to_radius(x, y, max_r)
    }
}

/// Двигает все базы комнаты (Гиперпрыжок, Движки, выталкивание дисками, гравитация, перенос патруля и кристаллов).
pub(crate) fn step_base_movements(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &[Attractor],
    crystals: &mut [Crystal],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || bases.is_empty() {
        return;
    }

    let old_positions: Vec<(u32, f32, f32, Circle)> = bases
        .iter()
        .map(|(&id, b)| (id, b.x, b.y, b.grid.welzl()))
        .collect();

    // Предварительно разрешаем `(tx, ty, target_r)` для `BaseMotion::Order { target: Focus(..), .. }`,
    // чтобы не заимствовать `bases` одновременно с мутацией.
    let mut focus_goals: BTreeMap<u32, (f32, f32, f32)> = BTreeMap::new();
    for (&id, base) in bases.iter() {
        if let BaseMotion::Order {
            target: OrderTarget::Focus(target_ref),
            ..
        } = base.motion
            && let Some(goal) = resolve_focus_stop_goal(target_ref, bases, attractors, crystals, balance)
        {
            focus_goals.insert(id, goal);
        }
    }

    // 1. Автомат `Teleporting` / `Order` (по полярной дуге).
    for (&id, base) in bases.iter_mut() {
        match base.motion {
            BaseMotion::Teleporting {
                target_x,
                target_y,
                remaining_sec,
            } => {
                let welzl = base.grid.welzl();
                let r_dock = arena::dock_radius(welzl.radius, balance);
                teleport::pull_patrol_for_teleport(
                    id,
                    base.x,
                    base.y,
                    base.x + welzl.x,
                    base.y + welzl.y,
                    r_dock,
                    drones,
                    dt_sec,
                    balance,
                );
                let next_sec = remaining_sec - dt_sec;
                if next_sec <= 0.0 {
                    base.x = target_x;
                    base.y = target_y;
                    base.motion = BaseMotion::Idle;
                } else {
                    base.motion = BaseMotion::Teleporting {
                        target_x,
                        target_y,
                        remaining_sec: next_sec,
                    };
                }
            }
            BaseMotion::Order {
                target: OrderTarget::Point { x: tx, y: ty },
                ..
            } => {
                let speed = base_move_speed(&base.grid, balance);
                if speed <= 0.0
                    || step_base_move(&mut base.x, &mut base.y, tx, ty, 0.0, speed, dt_sec)
                {
                    base.motion = BaseMotion::Idle;
                }
            }
            BaseMotion::Order {
                target: OrderTarget::Focus(_),
                ..
            } => {
                let speed = base_move_speed(&base.grid, balance);
                if speed > 0.0
                    && let Some(&(gx, gy, target_r)) = focus_goals.get(&id)
                {
                    let (tx, ty) =
                        clamp_base_target(gx, gy, base.grid.hq_level(), base.grid.welzl(), balance);
                    let stop_dist = arena::zone_radius(base.grid.hq_level(), balance) + target_r;
                    let _ = step_base_move(&mut base.x, &mut base.y, tx, ty, stop_dist, speed, dt_sec);
                }
            }
            BaseMotion::Idle => {}
        }
    }

    // 2. Мягкое выталкивание пересекающихся баз по дискам Ядра и Узлов без зазоров.
    // Заряжающие телепорт базы не сдвигаются чужим давлением.
    let mut all_disks: Vec<push::BaseDisk> = Vec::with_capacity(bases.len() * 2);
    let mut step1_pos: BTreeMap<u32, (f32, f32)> = BTreeMap::new();
    for (&id, base) in bases.iter() {
        step1_pos.insert(id, (base.x, base.y));
        all_disks.extend(push::collect_base_disks(
            id,
            base.x,
            base.y,
            &base.grid,
            balance,
        ));
    }
    for (id, dx, dy) in push::compute_base_push_deltas(&all_disks, dt_sec, balance) {
        if let Some(base) = bases.get_mut(&id)
            && !base.motion.is_teleporting()
        {
            base.x += dx;
            base.y += dy;
        }
    }

    // 3. Гравитация колец + финальный зажим внутри арены + один перенос патруля.
    for (id, old_x, old_y, welzl) in old_positions {
        let Some(base) = bases.get_mut(&id) else {
            continue;
        };
        let hq_level = base.grid.hq_level();
        if !base.motion.is_teleporting() {
            step_mass_gravity(&mut base.x, &mut base.y, hq_level, welzl, dt_sec, balance);
        }
        let max_r = (balance.world.map_radius - arena::zone_radius(hq_level, balance)).max(1.0);
        (base.x, base.y) = arena::clamp_to_radius(base.x, base.y, max_r);

        let r_dock = arena::dock_radius(welzl.radius, balance);
        carry_patrol_drones(
            id,
            old_x + welzl.x,
            old_y + welzl.y,
            r_dock,
            base.x - old_x,
            base.y - old_y,
            drones,
        );
    }

    for disk in &mut all_disks {
        if let (Some(&(sx, sy)), Some(base)) =
            (step1_pos.get(&disk.owner_id), bases.get(&disk.owner_id))
        {
            disk.x += base.x - sx;
            disk.y += base.y - sy;
        }
    }
    push::push_crystals_out_of_bases(&all_disks, crystals, dt_sec, balance);
}

fn resolve_focus_stop_goal(
    target_ref: StaticTargetRef,
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    balance: &BalanceConfig,
) -> Option<(f32, f32, f32)> {
    match target_ref {
        StaticTargetRef::Building(ts) => {
            let tb = bases.get(&ts.owner_id)?;
            tb.grid.has_building(ts.slot).then(|| {
                (
                    tb.x,
                    tb.y,
                    arena::zone_radius(tb.grid.hq_level(), balance),
                )
            })
        }
        StaticTargetRef::Attractor(id) => attractors
            .iter()
            .find(|a| a.id == id && a.hp > 0.0)
            .map(|a| (a.x, a.y, a.radius)),
        StaticTargetRef::Crystal(id) => crystals
            .iter()
            .find(|c| c.id == id && c.hp > 0.0)
            .map(|c| (c.x, c.y, c.radius)),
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

fn step_mass_gravity(
    x: &mut f32,
    y: &mut f32,
    hq_level: u8,
    welzl: Circle,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let r = x.hypot(*y);
    let target_min_r = min_ring_target_radius(hq_level, welzl, balance);

    if r < target_min_r {
        let step = (balance.world.max_base_speed * dt_sec).min(target_min_r - r);
        let (dir_x, dir_y) = arena::safe_unit_dir(*x, *y, r);
        *x += dir_x * step;
        *y += dir_y * step;
    }
}

fn min_ring_target_radius(hq_level: u8, welzl: Circle, balance: &BalanceConfig) -> f32 {
    let min_border = arena::min_ring_border(hq_level, balance);
    if min_border > 0.0 {
        min_border + welzl.radius + welzl.x.hypot(welzl.y) + GARRISON_BORDER_PAD_PX
    } else {
        0.0
    }
}

/// Двигает базу `(x, y)` к точке `(tx, ty)` по полярной дуге с остановкой на `stop_dist`;
/// возвращает `true` при достижении цели.
fn step_base_move(
    x: &mut f32,
    y: &mut f32,
    tx: f32,
    ty: f32,
    stop_dist: f32,
    speed: f32,
    dt_sec: f32,
) -> bool {
    if speed <= 0.0 || dt_sec <= 0.0 {
        return false;
    }

    let dx = tx - *x;
    let dy = ty - *y;
    let dist = dx.hypot(dy);
    if dist <= stop_dist + BASE_ARRIVE_EPS_PX {
        return true;
    }

    let remaining = dist - stop_dist;
    let step = (speed * dt_sec).min(remaining);
    let (dir_x, dir_y) = arena::polar_step_direction(*x, *y, tx, ty);
    *x += dir_x * step;
    *y += dir_y * step;
    step >= remaining - 1e-3
}

fn carry_patrol_drones(
    owner_id: u32,
    old_welzl_x: f32,
    old_welzl_y: f32,
    r_dock: f32,
    dx: f32,
    dy: f32,
    drones: &mut [Drone],
) {
    if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
        return;
    }
    let r_dock_sq = r_dock * r_dock;
    for d in drones {
        if d.owner_id == owner_id
            && d.state == DroneState::Garrison
            && (d.x - old_welzl_x).powi(2) + (d.y - old_welzl_y).powi(2) <= r_dock_sq
        {
            d.x += dx;
            d.y += dy;
        }
    }
}
