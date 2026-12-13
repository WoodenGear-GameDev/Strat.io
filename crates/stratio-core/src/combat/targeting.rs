//! Выбор боевой цели по приоритетам, `Shared Breach Target` и авто-перевод фокуса к Ядру.
//! Опирается на docs/architecture.md §8.

use std::collections::HashMap;

use crate::building::{BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneKind};
use crate::grid::{self, AxialCoord};
use crate::movement;
use crate::world::PlayerBase;

use super::los;

/// Конкретная боевая цель (`hitscan` или ближний бой).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CombatTarget {
    /// Вражеский дрон (индекс в текущем срезе `drones`).
    DroneIndex(usize),
    /// Вражеское живое здание `(owner_id, slot)`.
    Building { owner_id: u32, slot: SlotId },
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
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });

    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::INFINITY;

    for (&slot, b) in target_base.grid.buildings() {
        if b.hp <= 0.0 || slot == destroyed_slot {
            continue;
        }
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
        // Предпочитаем модули, лежащие ближе к Ядру и рядом с предыдущей целью пролома.
        let dist_to_hq = cx.hypot(cy);
        let dist_to_prev = (cx - dx).hypot(cy - dy);
        let score = dist_to_hq * 1.2 + dist_to_prev;
        if score < best_score {
            best_score = score;
            best_slot = Some(slot);
        }
    }

    best_slot.or_else(|| {
        target_base
            .grid
            .buildings()
            .get(&hq_slot)
            .filter(|b| b.hp > 0.0)
            .map(|_| hq_slot)
    })
}

/// Выбирает цель для Турели по приоритетам прототипа:
/// 1. Ручной фокус / `Shared Breach Target` (с подстановкой преграждающего модуля на луче LoS).
/// 2. Срочная самооборона: вражеские дроны в `<= 65` px от края зоны или самой турели.
/// 3. Ближайший вражеский дрон в `range`.
/// 4. Ближайшее вражеское здание без щита в `range` (с проверкой LoS).
///
/// Возвращает `(цель, возможный_обновлённый_breach_target)`.
#[allow(clippy::too_many_arguments)]
pub fn pick_turret_target(
    owner_id: u32,
    owner_base: &PlayerBase,
    turret_x: f32,
    turret_y: f32,
    range: f32,
    bases: &HashMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> (Option<CombatTarget>, Option<(u32, SlotId)>) {
    let hex_size = balance.world.hex_size;

    // 1. Ручной фокус или `shared_breach_target`.
    let preferred = owner_base.manual_focus.or(owner_base.shared_breach_target);
    if let Some((target_owner, target_slot)) = preferred
        && target_owner != owner_id
        && let Some(target_base) = bases.get(&target_owner)
        && !target_base.has_shield()
        && let Some(hit_slot) =
            los::first_hit_building_on_ray(turret_x, turret_y, target_base, target_slot, balance)
    {
        let (bx, by) = building_world_pos(target_base, hit_slot, hex_size);
        if (bx - turret_x).hypot(by - turret_y) <= range {
            return (
                Some(CombatTarget::Building {
                    owner_id: target_owner,
                    slot: hit_slot,
                }),
                Some((target_owner, hit_slot)),
            );
        }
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
        if dist_turret <= urgent_turret_r || dist_zone <= urgent_zone_r {
            if best_urgent.is_none_or(|(_, best_d)| dist_turret < best_d) {
                best_urgent = Some((idx, dist_turret));
            }
        }
    }
    if let Some((idx, _)) = best_urgent {
        return (Some(CombatTarget::DroneIndex(idx)), None);
    }

    // 3. Ближайший вражеский дрон в дальности.
    if let Some(idx) = find_nearest_enemy_drone(owner_id, turret_x, turret_y, range, drones) {
        return (Some(CombatTarget::DroneIndex(idx)), None);
    }

    // 4. Ближайшее вражеское здание без щита в дальности (с проверкой LoS).
    if let Some((target_owner, slot)) =
        find_nearest_enemy_building(owner_id, turret_x, turret_y, range, false, bases, balance)
        && let Some(target_base) = bases.get(&target_owner)
        && let Some(hit_slot) =
            los::first_hit_building_on_ray(turret_x, turret_y, target_base, slot, balance)
    {
        return (
            Some(CombatTarget::Building {
                owner_id: target_owner,
                slot: hit_slot,
            }),
            None,
        );
    }

    (None, None)
}

/// Выбирает цель для дрона-Стрелка (`hitscan`): при фокусе на здании игнорирует вражеских юнитов.
pub fn pick_shooter_target(
    drone: &Drone,
    focus_building: Option<(u32, SlotId)>,
    bases: &HashMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let range = balance.drones.spec(DroneKind::Shooter).range;
    let hex_size = balance.world.hex_size;

    if let Some((target_owner, target_slot)) = focus_building
        && target_owner != drone.owner_id
        && let Some(target_base) = bases.get(&target_owner)
        && !target_base.has_shield()
        && let Some(hit_slot) =
            los::first_hit_building_on_ray(drone.x, drone.y, target_base, target_slot, balance)
    {
        let (bx, by) = building_world_pos(target_base, hit_slot, hex_size);
        if (bx - drone.x).hypot(by - drone.y) <= range {
            return Some(CombatTarget::Building {
                owner_id: target_owner,
                slot: hit_slot,
            });
        }
        return None;
    }

    if let Some(idx) = find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, range, drones) {
        return Some(CombatTarget::DroneIndex(idx));
    }

    let (target_owner, slot) =
        find_nearest_enemy_building(drone.owner_id, drone.x, drone.y, range, false, bases, balance)?;
    let target_base = bases.get(&target_owner)?;
    let hit_slot = los::first_hit_building_on_ray(drone.x, drone.y, target_base, slot, balance)?;
    Some(CombatTarget::Building {
        owner_id: target_owner,
        slot: hit_slot,
    })
}

/// Выбирает цель погони для дрона в пределах `aggro_range` (или тревоги гарнизона).
/// Для Титана действует осадный приоритет `Турели -> Ядро -> остальные здания -> дроны`.
pub fn pick_aggro_target(
    drone: &Drone,
    search_range: f32,
    focus_building: Option<(u32, SlotId)>,
    bases: &HashMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    let hex_size = balance.world.hex_size;

    // При фокусе на вражеском здании дрон игнорирует вражеских юнитов (docs/architecture.md §8).
    if let Some((target_owner, target_slot)) = focus_building
        && target_owner != drone.owner_id
        && let Some(target_base) = bases.get(&target_owner)
        && !target_base.has_shield()
        && target_base
            .grid
            .buildings()
            .get(&target_slot)
            .is_some_and(|b| b.hp > 0.0)
    {
        return Some(building_world_pos(target_base, target_slot, hex_size));
    }

    if drone.kind == DroneKind::Titan {
        if let Some((owner_id, slot)) = find_nearest_enemy_building(
            drone.owner_id,
            drone.x,
            drone.y,
            search_range,
            true,
            bases,
            balance,
        ) && let Some(tb) = bases.get(&owner_id)
        {
            return Some(building_world_pos(tb, slot, hex_size));
        }
    }

    if let Some(idx) =
        find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, search_range, drones)
    {
        return Some((drones[idx].x, drones[idx].y));
    }

    let (owner_id, slot) = find_nearest_enemy_building(
        drone.owner_id,
        drone.x,
        drone.y,
        search_range,
        false,
        bases,
        balance,
    )?;
    let tb = bases.get(&owner_id)?;
    Some(building_world_pos(tb, slot, hex_size))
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
    bases: &HashMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> Option<(u32, SlotId)> {
    let hex_size = balance.world.hex_size;
    let mut best: Option<(u32, SlotId, u8, f32)> = None;

    for (&other_id, other_base) in bases {
        if other_id == owner_id || other_base.has_shield() {
            continue;
        }
        let welzl = grid::open_hexes_enclosing_circle(other_base.grid.open_hexes(), hex_size);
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
                Some((_, _, best_tier, best_dist)) => {
                    tier < best_tier || (tier == best_tier && dist < best_dist)
                }
            };
            if is_better {
                best = Some((other_id, slot, tier, dist));
            }
        }
    }

    best.map(|(id, slot, _, _)| (id, slot))
}
