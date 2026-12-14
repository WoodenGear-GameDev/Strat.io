//! Движение баз на Движках (полярная дуга), гравитация 3 колец, скольжение дисками и перенос патруля.
//! Опирается на docs/architecture.md §4, §7 и §8.
//!
//! Порядок шагов внутри тика гарантирует пространственные инварианты:
//! 1) `Teleporting` / `MoveTo` (полярная дуга);
//! 2) мягкое выталкивание дисками (Ульи и заряжающие телепорт базы заякорены);
//! 3) гравитация колец и финальный кламп к `map_radius`;
//! 4) один проход переноса гарнизонных дронов на итоговый сдвиг `(dx, dy)` базы.

use std::collections::BTreeMap;

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::types::BuildingKind;
use crate::world::{BaseMotion, Drone, DroneState, PlayerBase};

use super::{push, teleport};

/// Порог прибытия базы к цели `BaseMove` (px).
const BASE_ARRIVE_EPS_PX: f32 = 2.0;
/// Радиус захвата гарнизонных дронов сверх `zone_radius` при переносе базы (`docs/architecture.md` §8).
const PATROL_CARRY_EXTRA_PX: f32 = 120.0;

/// Задаёт точку движения базы на Движках (`BaseMove`), игнорируется во время зарядки телепорта.
pub(crate) fn set_base_move(base: &mut PlayerBase, x: f32, y: f32, balance: &BalanceConfig) {
    if matches!(base.motion, BaseMotion::Teleporting { .. }) {
        return;
    }
    let (cx, cy) = clamp_base_target(x, y, base.grid.hq_level(), balance);
    base.motion = BaseMotion::MoveTo { x: cx, y: cy };
}

/// Двигает все базы комнаты (Гиперпрыжок, Движки, выталкивание дисками, гравитация и перенос патруля).
pub(crate) fn step_base_movements(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || bases.is_empty() {
        return;
    }

    // Запоминаем стартовые координаты каждой базы, чтобы перенести патруль ровно один раз в конце.
    let old_positions: BTreeMap<u32, (f32, f32)> =
        bases.iter().map(|(&id, b)| (id, (b.x, b.y))).collect();

    // 1. Автомат `Teleporting` / `MoveTo` (по полярной дуге).
    for (&id, base) in bases.iter_mut() {
        match base.motion {
            BaseMotion::Teleporting {
                target_x,
                target_y,
                remaining_sec,
            } => {
                teleport::pull_patrol_for_teleport(id, base.x, base.y, drones, dt_sec, balance);
                let next_sec = remaining_sec - dt_sec;
                if next_sec <= 0.0 {
                    base.x = target_x;
                    base.y = target_y;
                    base.motion = BaseMotion::Idle;
                    base.combat.manual_focus = None;
                } else {
                    base.motion = BaseMotion::Teleporting {
                        target_x,
                        target_y,
                        remaining_sec: next_sec,
                    };
                }
            }
            BaseMotion::MoveTo { x: tx, y: ty } => {
                let speed = base_move_speed(&base.grid, balance);
                if speed <= 0.0
                    || step_base_move(&mut base.x, &mut base.y, tx, ty, speed, dt_sec)
                {
                    base.motion = BaseMotion::Idle;
                }
            }
            BaseMotion::Idle => {}
        }
    }

    // 2. Мягкое выталкивание пересекающихся баз по дискам Ядра (`40`) и Узлов (`50`).
    // Стационарные Ульи и заряжающие телепорт базы не сдвигаются чужим давлением.
    let mut all_disks: Vec<push::BaseDisk> = Vec::with_capacity(bases.len() * 2);
    for (&id, base) in bases.iter() {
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
            && !base.is_hive()
            && !matches!(base.motion, BaseMotion::Teleporting { .. })
        {
            base.x += dx;
            base.y += dy;
        }
    }

    // 3. Гравитация 3 колец + финальный зажим внутри арены (после пуша!) + один перенос патруля.
    for (&id, base) in bases.iter_mut() {
        let hq_level = base.grid.hq_level();
        if !base.is_hive() && !matches!(base.motion, BaseMotion::Teleporting { .. }) {
            step_mass_gravity(&mut base.x, &mut base.y, hq_level, dt_sec, balance);
        } else {
            clamp_to_arena(&mut base.x, &mut base.y, hq_level, balance);
        }

        if let Some(&(old_x, old_y)) = old_positions.get(&id) {
            let dx = base.x - old_x;
            let dy = base.y - old_y;
            let zr = arena::zone_radius(hq_level, balance);
            carry_patrol_drones(id, old_x, old_y, dx, dy, zr, drones);
        }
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
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let r = x.hypot(*y);
    let target_min_r = min_ring_target_radius(hq_level, balance);

    if r < target_min_r {
        let step = (balance.world.gravity_pull_strength * dt_sec)
            .min(balance.world.max_base_speed * dt_sec)
            .min(target_min_r - r);
        let (dir_x, dir_y) = if r > 1e-3 {
            (*x / r, *y / r)
        } else {
            (1.0, 0.0)
        };
        *x += dir_x * step;
        *y += dir_y * step;
    }

    clamp_to_arena(x, y, hq_level, balance);
}

fn clamp_to_arena(x: &mut f32, y: &mut f32, hq_level: u8, balance: &BalanceConfig) {
    let max_r = (balance.world.map_radius - arena::zone_radius(hq_level, balance)).max(1.0);
    let new_r = x.hypot(*y);
    if new_r > max_r {
        let scale = max_r / new_r;
        *x *= scale;
        *y *= scale;
    }
}

fn min_ring_target_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    let min_border = arena::min_ring_border(hq_level, balance);
    if min_border > 0.0 {
        min_border + balance.world.ring_margin
    } else {
        0.0
    }
}

fn clamp_base_target(x: f32, y: f32, hq_level: u8, balance: &BalanceConfig) -> (f32, f32) {
    let min_r = min_ring_target_radius(hq_level, balance);
    let max_r = (balance.world.map_radius - arena::zone_radius(hq_level, balance)).max(min_r + 1.0);
    let r = x.hypot(y);
    if r < min_r {
        if r > 1e-3 {
            let scale = min_r / r;
            (x * scale, y * scale)
        } else {
            (min_r, 0.0)
        }
    } else if r > max_r {
        let scale = max_r / r;
        (x * scale, y * scale)
    } else {
        (x, y)
    }
}

/// Двигает базу `(x, y)` к точке `(tx, ty)` по полярной дуге; возвращает `true` при достижении цели.
fn step_base_move(
    x: &mut f32,
    y: &mut f32,
    tx: f32,
    ty: f32,
    speed: f32,
    dt_sec: f32,
) -> bool {
    if speed <= 0.0 || dt_sec <= 0.0 {
        return false;
    }

    let dx = tx - *x;
    let dy = ty - *y;
    let dist = dx.hypot(dy);
    if dist <= BASE_ARRIVE_EPS_PX {
        return true;
    }

    let step = (speed * dt_sec).min(dist);
    let (dir_x, dir_y) = arena::polar_step_direction(*x, *y, tx, ty);
    *x += dir_x * step;
    *y += dir_y * step;
    step >= dist - 1e-3
}

fn carry_patrol_drones(
    owner_id: u32,
    old_base_x: f32,
    old_base_y: f32,
    dx: f32,
    dy: f32,
    zone_r: f32,
    drones: &mut [Drone],
) {
    if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
        return;
    }
    let carry_r = zone_r + PATROL_CARRY_EXTRA_PX;
    for d in drones {
        if d.owner_id == owner_id
            && d.state == DroneState::Garrison
            && (d.x - old_base_x).hypot(d.y - old_base_y) <= carry_r
        {
            d.x += dx;
            d.y += dy;
        }
    }
}
