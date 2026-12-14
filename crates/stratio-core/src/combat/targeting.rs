//! Выбор боевой цели по приоритетам и авто-перевод фокуса к Ядру.
//! Опирается на docs/architecture.md §8.

use std::collections::BTreeMap;

use crate::building::{BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneKind};
use crate::grid;
use crate::movement;
use crate::world::PlayerBase;

use super::los;

/// Ссылка на конкретный модуль конкретной базы `(owner_id, slot)`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetSlot {
    pub owner_id: u32,
    pub slot: SlotId,
}

/// Конкретная боевая цель (`hitscan`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CombatTarget {
    /// Вражеский дрон (индекс в текущем срезе `drones`).
    DroneIndex(usize),
    /// Вражеское живое здание.
    Building(TargetSlot),
}

/// Мировые координаты центра здания `slot` на базе `base`.
pub fn building_world_pos(base: &PlayerBase, slot: SlotId, hex_size: f32) -> (f32, f32) {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    (base.x + cx, base.y + cy)
}

/// При разрушении сфокусированного вражеского модуля подбирает следующий живой модуль
/// той же базы ближе к её Ядру `(0, 0)` (`find_next_focus_toward_hq`, docs/architecture.md §8).
pub fn find_next_focus_toward_hq(
    target_base: &PlayerBase,
    destroyed_slot: SlotId,
    hex_size: f32,
) -> Option<SlotId> {
    let (dx, dy) = grid::axial_to_pixel(destroyed_slot.coord(), hex_size);
    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::INFINITY;

    for (&slot, b) in target_base.grid.buildings() {
        if b.hp <= 0.0 || slot == destroyed_slot {
            continue;
        }
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
        let score = cx.hypot(cy) * 1.2 + (cx - dx).hypot(cy - dy);
        if score < best_score {
            best_score = score;
            best_slot = Some(slot);
        }
    }
    best_slot
}

/// Выбирает цель для Турели по приоритетам:
/// 1. Ручной фокус (с подстановкой преграждающего модуля на луче LoS).
/// 2. Срочная самооборона: вражеские дроны в `<= 65` px от края зоны или самой турели.
/// 3. Ближайший вражеский дрон в `range`.
/// 4. Ближайшее вражеское здание без щита в `range` (с проверкой LoS).
pub fn pick_turret_target(
    owner_base: &PlayerBase,
    turret_x: f32,
    turret_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let owner_id = owner_base.id;

    // 1. Ручной фокус (если простреливается и в дальности).
    if let Some(focus) = owner_base.combat.manual_focus
        && let Some(hit) =
            resolve_focused_hit(owner_id, focus, turret_x, turret_y, range, bases, balance)
    {
        return Some(CombatTarget::Building(hit));
    }

    // 2. Срочная самооборона (`<= 65` px от края зоны или самой турели).
    let zr = movement::zone_radius(owner_base.grid.hq_level(), balance);
    let urgent_zone_r = zr + balance.combat.urgent_defense_range;
    let urgent_turret_r = balance.combat.urgent_defense_range;
    let mut best_urgent: Option<(usize, f32)> = None;

    for (idx, d) in drones.iter().enumerate() {
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        let dist_turret = (d.x - turret_x).hypot(d.y - turret_y);
        if dist_turret > range {
            continue;
        }
        let dist_zone = (d.x - owner_base.x).hypot(d.y - owner_base.y);
        if (dist_turret <= urgent_turret_r || dist_zone <= urgent_zone_r)
            && best_urgent.is_none_or(|(_, best_d)| dist_turret < best_d)
        {
            best_urgent = Some((idx, dist_turret));
        }
    }
    if let Some((idx, _)) = best_urgent {
        return Some(CombatTarget::DroneIndex(idx));
    }

    // 3. Ближайший вражеский дрон в дальности.
    if let Some(idx) = find_nearest_enemy_drone(owner_id, turret_x, turret_y, range, drones) {
        return Some(CombatTarget::DroneIndex(idx));
    }

    // 4. Ближайшее вражеское здание без щита в дальности (с проверкой LoS).
    let target =
        find_nearest_enemy_building(owner_id, turret_x, turret_y, range, false, bases, balance)?;
    let hit = resolve_focused_hit(owner_id, target, turret_x, turret_y, range, bases, balance)?;
    Some(CombatTarget::Building(hit))
}

/// Выбирает цель для дрона-Стрелка (`hitscan`): при фокусе на здании игнорирует вражеских юнитов.
pub fn pick_shooter_target(
    drone: &Drone,
    focus_building: Option<TargetSlot>,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let range = balance.drones.spec(DroneKind::Shooter).range;

    if let Some(focus) = focus_building {
        return resolve_focused_hit(drone.owner_id, focus, drone.x, drone.y, range, bases, balance)
            .map(CombatTarget::Building);
    }

    if let Some(idx) = find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, range, drones) {
        return Some(CombatTarget::DroneIndex(idx));
    }

    let target = find_nearest_enemy_building(
        drone.owner_id,
        drone.x,
        drone.y,
        range,
        false,
        bases,
        balance,
    )?;
    let hit =
        resolve_focused_hit(drone.owner_id, target, drone.x, drone.y, range, bases, balance)?;
    Some(CombatTarget::Building(hit))
}

/// Выбирает цель погони для дрона в пределах `search_range` (или тревоги гарнизона).
/// Для Титана действует осадный приоритет `Турели -> Ядро -> остальные здания -> дроны`.
pub fn pick_aggro_target(
    drone: &Drone,
    search_range: f32,
    focus_building: Option<TargetSlot>,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    let hex_size = balance.world.hex_size;

    // При фокусе на вражеском здании дрон игнорирует вражеских юнитов (docs/architecture.md §8).
    if let Some(focus) = focus_building
        && focus.owner_id != drone.owner_id
        && let Some(tb) = bases.get(&focus.owner_id)
        && !tb.combat.has_shield()
        && tb.grid.buildings().get(&focus.slot).is_some_and(|b| b.hp > 0.0)
    {
        return Some(building_world_pos(tb, focus.slot, hex_size));
    }

    if drone.kind == DroneKind::Titan
        && let Some(target) = find_nearest_enemy_building(
            drone.owner_id,
            drone.x,
            drone.y,
            search_range,
            true,
            bases,
            balance,
        )
        && let Some(tb) = bases.get(&target.owner_id)
    {
        return Some(building_world_pos(tb, target.slot, hex_size));
    }

    if let Some(idx) =
        find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, search_range, drones)
    {
        return Some((drones[idx].x, drones[idx].y));
    }

    let target = find_nearest_enemy_building(
        drone.owner_id,
        drone.x,
        drone.y,
        search_range,
        false,
        bases,
        balance,
    )?;
    let tb = bases.get(&target.owner_id)?;
    Some(building_world_pos(tb, target.slot, hex_size))
}

/// Проверяет LoS и дальность до сфокусированного вражеского модуля (подставляя преграду на луче).
fn resolve_focused_hit(
    owner_id: u32,
    focus: TargetSlot,
    from_x: f32,
    from_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> Option<TargetSlot> {
    if focus.owner_id == owner_id {
        return None;
    }
    let target_base = bases.get(&focus.owner_id)?;
    if target_base.combat.has_shield() {
        return None;
    }
    let hit_slot =
        los::first_hit_building_on_ray(from_x, from_y, target_base, focus.slot, balance)?;
    let (bx, by) = building_world_pos(target_base, hit_slot, balance.world.hex_size);
    if (bx - from_x).hypot(by - from_y) <= range {
        Some(TargetSlot {
            owner_id: focus.owner_id,
            slot: hit_slot,
        })
    } else {
        None
    }
}

fn find_nearest_enemy_drone(
    owner_id: u32,
    x: f32,
    y: f32,
    max_range: f32,
    drones: &[Drone],
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, d) in drones.iter().enumerate() {
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        let dist = (d.x - x).hypot(d.y - y);
        if dist <= max_range && best.is_none_or(|(_, bd)| dist < bd) {
            best = Some((idx, dist));
        }
    }
    best.map(|(idx, _)| idx)
}

fn find_nearest_enemy_building(
    owner_id: u32,
    x: f32,
    y: f32,
    max_range: f32,
    titan_priority: bool,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> Option<TargetSlot> {
    let hex_size = balance.world.hex_size;
    let mut best: Option<(TargetSlot, u8, f32)> = None;

    for (&other_id, other_base) in bases {
        if other_id == owner_id || other_base.combat.has_shield() {
            continue;
        }
        let welzl = other_base.grid.welzl();
        if (other_base.x + welzl.x - x).hypot(other_base.y + welzl.y - y)
            > max_range + welzl.radius + 32.0
        {
            continue;
        }

        for (&slot, b) in other_base.grid.buildings() {
            if b.hp <= 0.0 {
                continue;
            }
            let (bx, by) = building_world_pos(other_base, slot, hex_size);
            let dist = (bx - x).hypot(by - y);
            if dist > max_range {
                continue;
            }
            let tier = if titan_priority {
                match b.kind {
                    BuildingKind::Turret => 0,
                    BuildingKind::Hq => 1,
                    _ => 2,
                }
            } else {
                0
            };
            let is_better = match best {
                None => true,
                Some((_, best_tier, best_dist)) => {
                    tier < best_tier || (tier == best_tier && dist < best_dist)
                }
            };
            if is_better {
                best = Some((
                    TargetSlot {
                        owner_id: other_id,
                        slot,
                    },
                    tier,
                    dist,
                ));
            }
        }
    }

    best.map(|(target, _, _)| target)
}
