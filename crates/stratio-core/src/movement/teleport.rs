//! Гиперпрыжок базы: формула цены, валидация точки, зарядка `1.05` с и стягивание патруля.
//! Опирается на docs/architecture.md §7 и §8.

use std::collections::BTreeMap;

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::types::{ActionError, BuildingKind};
use crate::vision::{self, VisionArea};
use crate::world::{BaseMotion, BaseShield, Drone, DroneState, PlayerBase};

use super::push::{self, BaseDisk};

/// Дополнительный отступ диска Узла от внутренней границы кольца при телепорте (`docs/architecture.md` §8).
const NODE_RING_BORDER_PAD_PX: f32 = 20.0;
/// Минимальная дистанция стягивания патрульного дрона к центру Ядра во время зарядки.
const TELEPORT_PULL_STOP_PX: f32 = 6.0;

/// Запускает зарядку Гиперпрыжка (`1.05` с): проверяет обзор, клиренсы и Энергию,
/// списывает цену через `EconomyState::spend_energy`, сбрасывает щит и переводит в `Teleporting`.
pub(crate) fn start_teleport(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    player_id: u32,
    to_x: f32,
    to_y: f32,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let Some(base) = bases.get(&player_id) else {
        return Err(ActionError::InvalidSlot);
    };
    if matches!(base.motion, BaseMotion::Teleporting { .. }) {
        return Err(ActionError::InvalidSlot);
    }

    let vision = vision::collect_player_vision(player_id, base.x, base.y, &base.grid, drones, balance);
    let mut all_disks = Vec::new();
    for (&id, other) in bases.iter() {
        if id != player_id {
            all_disks.extend(push::collect_base_disks(
                id,
                other.x,
                other.y,
                &other.grid,
                balance,
            ));
        }
    }
    if !can_teleport_to(player_id, &base.grid, to_x, to_y, &vision, &all_disks, balance) {
        return Err(ActionError::InvalidSlot);
    }

    let cost = teleport_cost(&base.grid, base.x, base.y, to_x, to_y, balance);
    let Some(base_mut) = bases.get_mut(&player_id) else {
        return Err(ActionError::InvalidSlot);
    };
    if !base_mut.economy.spend_energy(cost) {
        return Err(ActionError::NotEnoughResources);
    }

    base_mut.combat.shield = BaseShield::None;
    base_mut.motion = BaseMotion::Teleporting {
        target_x: to_x,
        target_y: to_y,
        remaining_sec: balance.world.teleport_charge_sec,
    };
    Ok(())
}

/// Вычисляет стоимость Гиперпрыжка в Энергии:
/// `round(27 + combat_level_sum * 8 + dist * 0.05 + |target_r - r_eq| * 0.08)`.
pub fn teleport_cost(
    grid_data: &BaseGrid,
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    balance: &BalanceConfig,
) -> f32 {
    let mut combat_level_sum = 0.0_f32;
    for b in grid_data.buildings().values() {
        if b.kind == BuildingKind::Turret || b.kind == BuildingKind::Barracks {
            combat_level_sum += b.level as f32;
        }
    }

    let dist = (to_x - from_x).hypot(to_y - from_y);
    let target_r = to_x.hypot(to_y);
    let r_eq = arena::equilibrium_radius(grid_data.hq_level(), balance);
    let w = &balance.world;

    (w.teleport_base_cost
        + combat_level_sum * w.teleport_module_cost
        + dist * w.teleport_dist_factor
        + (target_r - r_eq).abs() * w.teleport_ring_penalty)
        .round()
}

/// Проверяет, допустим ли Гиперпрыжок в точку `(to_x, to_y)`:
/// 1) точка раскрыта обзором; 2) диски Ядра и Узлов в границах кольца и арены; 3) клиренсы `40/50`.
pub fn can_teleport_to(
    owner_id: u32,
    grid_data: &BaseGrid,
    to_x: f32,
    to_y: f32,
    vision_areas: &[VisionArea],
    all_other_disks: &[BaseDisk],
    balance: &BalanceConfig,
) -> bool {
    if !to_x.is_finite() || !to_y.is_finite() {
        return false;
    }
    if !vision::is_point_visible(to_x, to_y, vision_areas, 0.0) {
        return false;
    }

    let hq_level = grid_data.hq_level();
    let my_zr = arena::zone_radius(hq_level, balance);
    let min_border = arena::min_ring_border(hq_level, balance);
    let max_r = balance.world.map_radius;

    let future_disks = push::collect_base_disks(owner_id, to_x, to_y, grid_data, balance);
    for disk in &future_disks {
        let dist_from_center = disk.x.hypot(disk.y);
        if dist_from_center + disk.radius > max_r {
            return false;
        }
        if min_border > 0.0 {
            let extra = if disk.is_node {
                disk.radius + NODE_RING_BORDER_PAD_PX
            } else {
                my_zr
            };
            if dist_from_center < min_border + extra {
                return false;
            }
        }

        for other in all_other_disks {
            if other.owner_id == owner_id {
                continue;
            }
            let clearance = if disk.is_node || other.is_node {
                balance.world.teleport_node_clearance
            } else {
                balance.world.teleport_zone_clearance
            };
            if (disk.x - other.x).hypot(disk.y - other.y) < disk.radius + other.radius + clearance {
                return false;
            }
        }
    }

    true
}

/// Во время зарядки Гиперпрыжка (`1.05` с) стягивает гарнизонных дронов к Ядру (`320` px/s).
pub(super) fn pull_patrol_for_teleport(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let step = balance.world.teleport_patrol_pull_speed * dt_sec;
    for d in drones {
        if d.owner_id != owner_id || d.state != DroneState::Garrison {
            continue;
        }
        let dx = base_x - d.x;
        let dy = base_y - d.y;
        let dist = dx.hypot(dy);
        if dist > TELEPORT_PULL_STOP_PX {
            let mv = step.min(dist);
            d.x += (dx / dist) * mv;
            d.y += (dy / dist) * mv;
        }
    }
}
