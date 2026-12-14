//! Гиперпрыжок базы: формула цены, валидация точки, зарядка `1.05` с и стягивание патруля.
//! Опирается на docs/architecture.md §7 и §8.

use std::collections::BTreeMap;

use crate::building::{ActionError, BaseGrid, BuildingKind};
use crate::combat::BaseShield;
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneState};
use crate::grid;
use crate::world::PlayerBase;

use super::engine::BaseMotion;
use super::push::{self, BaseDisk};
use super::rings;

/// Круг обзора для проверки `has_vision_at` при валидации точки Гиперпрыжка и тумана войны.
#[derive(Clone, Copy)]
pub struct VisionArea {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Пытается запустить зарядку Гиперпрыжка (`1.05` с): проверяет обзор, клиренсы и Энергию,
/// списывает цену, немедленно сбрасывает щит и переводит `motion` в `BaseMotion::Teleporting`.
pub fn start_teleport(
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

    let vision = collect_player_vision(player_id, base.x, base.y, &base.grid, drones, balance);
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
    if base_mut.economy.energy < cost {
        return Err(ActionError::NotEnoughResources);
    }

    base_mut.economy.energy -= cost;
    base_mut.combat.shield = BaseShield::None;
    base_mut.motion = BaseMotion::Teleporting {
        target_x: to_x,
        target_y: to_y,
        remaining_sec: balance.world.teleport_charge_sec,
    };
    Ok(())
}

/// Вычисляет стоимость Гиперпрыжка в Энергии по формуле прототипа:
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
    let r_eq = rings::equilibrium_radius(grid_data.hq_level(), balance);
    let w = &balance.world;

    (w.teleport_base_cost
        + combat_level_sum * w.teleport_module_cost
        + dist * w.teleport_dist_factor
        + (target_r - r_eq).abs() * w.teleport_ring_penalty)
        .round()
}

/// Проверяет, допустим ли Гиперпрыжок в точку `(to_x, to_y)`:
/// 1. Точка раскрыта обзором игрока (`has_vision_at`).
/// 2. Диск Ядра и диски всех своих Узлов не заходят за границу арены и внутреннюю границу кольца.
/// 3. Соблюдены клиренсы `40` px до чужих баз и `50` px до чужих Узлов.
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

    // 1. Точка должна находиться внутри хотя бы одного круга обзора игрока.
    let has_vision = vision_areas
        .iter()
        .any(|v| (to_x - v.x).hypot(to_y - v.y) <= v.radius);
    if !has_vision {
        return false;
    }

    let hq_level = grid_data.hq_level();
    let my_zr = rings::zone_radius(hq_level, balance);
    let min_border = rings::min_ring_border(hq_level, balance);
    let max_r = balance.world.map_radius;

    // 2. Проверяем Ядро и все живые Узлы в будущей точке `(to_x, to_y)`.
    let future_disks = super::push::collect_base_disks(owner_id, to_x, to_y, grid_data, balance);
    for disk in &future_disks {
        let dist_from_center = disk.x.hypot(disk.y);
        if dist_from_center + disk.radius > max_r {
            return false;
        }
        if min_border > 0.0 {
            let extra = if disk.is_node { disk.radius + 20.0 } else { my_zr };
            if dist_from_center < min_border + extra {
                return false;
            }
        }

        // 3. Клиренсы до чужих дисков (`40` Ядро / `50` Узел).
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
pub fn pull_patrol_for_teleport(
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
        if dist > 6.0 {
            let mv = step.min(dist);
            d.x += (dx / dist) * mv;
            d.y += (dy / dist) * mv;
        }
    }
}

/// Собирает круги обзора одного игрока (`Ядро + бонус Турелей`, `Узлы`, `живые дроны`).
/// Единая функция используется и для `can_teleport_to`, и для серверного тумана войны, и для камеры!
pub fn collect_player_vision(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    grid_data: &BaseGrid,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Vec<VisionArea> {
    let w = &balance.world;
    let turret_count = grid_data.count_kind(BuildingKind::Turret) as f32;
    let turret_bonus = (turret_count * w.turret_vision_per_turret).min(w.turret_vision_cap);
    let base_r = rings::zone_radius(grid_data.hq_level(), balance) + w.base_vision_extra + turret_bonus;

    let mut areas = vec![VisionArea {
        x: base_x,
        y: base_y,
        radius: base_r,
    }];

    let node_disk_r = (balance.buildings.node_hex_radius as f32 + 0.5) * w.hex_size;
    let node_vision_r = node_disk_r + w.node_vision_extra;
    for (&slot, b) in grid_data.buildings() {
        if b.kind == BuildingKind::Node {
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), w.hex_size);
            areas.push(VisionArea {
                x: base_x + cx,
                y: base_y + cy,
                radius: node_vision_r,
            });
        }
    }

    let unit_r = balance.drones.unit_vision_radius;
    for d in drones {
        if d.owner_id == owner_id {
            areas.push(VisionArea {
                x: d.x,
                y: d.y,
                radius: unit_r,
            });
        }
    }

    areas
}
