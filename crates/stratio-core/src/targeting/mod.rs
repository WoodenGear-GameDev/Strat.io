//! Read-only слой выбора боевых целей, проверки LoS и авто-перевода фокуса к Ядру (`docs/architecture.md` §8).
//! Не мутирует `WorldState` и лежит ниже `drone/` и `combat/`, полностью разрывая цикл `drone ↔ combat`.

mod los;

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::grid;
use crate::types::{DroneKind, SlotId, TargetSlot};
use crate::world::{Drone, PlayerBase, SquadTarget};

pub(crate) use los::{first_hit_building_on_ray, segment_hits_circle};

/// Конкретная боевая цель для `hitscan`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CombatTarget {
    /// Вражеский дрон (индекс в текущем срезе `drones`).
    DroneIndex(usize),
    /// Вражеское живое здание.
    Building(TargetSlot),
}

/// Единое правило боя дрона для всех систем (`hitscan`, `melee`, `attractor_combat`).
#[derive(Clone, Copy)]
pub(crate) enum DroneCombatMode {
    /// Гарнизон: бьёт только вражеских дронов (здания и Аттракторы игнорируются).
    Garrison,
    /// Отряд в перелёте к `Point`: никого не атакует.
    PointTransit,
    /// Отряд прибыл на `Point`: бьёт любого врага, вошедшего в радиус.
    PointReady,
    /// Абсолютный фокус на конкретном вражеском модуле (и его базе при пробитии преграды).
    Entity(TargetSlot),
    /// Абсолютный фокус на конкретном Аттракторе.
    Attractor(u32),
}

impl DroneCombatMode {
    pub(crate) fn allows_drone_hit(self) -> bool {
        matches!(self, Self::Garrison | Self::PointReady)
    }

    pub(crate) fn allows_building_hit(self, target_base_id: u32) -> bool {
        matches!(self, Self::PointReady)
            || matches!(self, Self::Entity(ts) if ts.owner_id == target_base_id)
    }

    pub(crate) fn allows_attractor_hit(self, attractor_id: u32) -> bool {
        matches!(self, Self::PointReady)
            || matches!(self, Self::Attractor(id) if id == attractor_id)
    }
}

/// Определяет единый режим боя дрона по его роли (`Garrison`/`Squad`) и приказу владельца.
pub(crate) fn drone_combat_mode(
    drone: &Drone,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> DroneCombatMode {
    if !drone.state.is_squad() {
        return DroneCombatMode::Garrison;
    }
    let Some(owner) = bases.get(&drone.owner_id) else {
        return DroneCombatMode::Garrison;
    };
    match owner.squad.order.target() {
        Some(SquadTarget::Entity {
            target_player_id,
            slot,
            ..
        }) => DroneCombatMode::Entity(TargetSlot {
            owner_id: target_player_id,
            slot,
        }),
        Some(SquadTarget::Attractor { attractor_id, .. }) => {
            DroneCombatMode::Attractor(attractor_id)
        }
        Some(SquadTarget::Point { x, y }) => {
            if (x - drone.x).hypot(y - drone.y) <= balance.drones.manual_arrive_radius {
                DroneCombatMode::PointReady
            } else {
                DroneCombatMode::PointTransit
            }
        }
        None => DroneCombatMode::Garrison,
    }
}

/// При разрушении сфокусированного вражеского модуля подбирает следующий живой модуль
/// той же базы ближе к её Ядру `(0, 0)` (`find_next_focus_toward_hq`).
pub(crate) fn find_next_focus_toward_hq(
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
/// 2. Срочная самооборона (`<= 65` px от края зоны или самой турели).
/// 3. Ближайший вражеский дрон в `range`.
/// 4. Ближайшее вражеское здание без щита в `range` (с проверкой LoS).
pub(crate) fn pick_turret_target(
    owner_base: &PlayerBase,
    turret_x: f32,
    turret_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let owner_id = owner_base.id;

    if let Some(focus) = owner_base.combat.manual_focus
        && let Some(hit) =
            resolve_focused_hit(owner_id, focus, turret_x, turret_y, range, bases, balance)
    {
        return Some(CombatTarget::Building(hit));
    }

    let zr = arena::zone_radius(owner_base.grid.hq_level(), balance);
    let urgent_zone_r = zr + balance.combat.urgent_defense_range;
    let urgent_turret_r = balance.combat.urgent_defense_range;
    let mut best_urgent: Option<(usize, f32)> = None;
    let mut best_any: Option<(usize, f32)> = None;

    for (idx, d) in drones.iter().enumerate() {
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        let dist_turret = (d.x - turret_x).hypot(d.y - turret_y);
        if dist_turret > range {
            continue;
        }
        if best_any.is_none_or(|(_, best_d)| dist_turret < best_d) {
            best_any = Some((idx, dist_turret));
        }
        let dist_zone = (d.x - owner_base.x).hypot(d.y - owner_base.y);
        if (dist_turret <= urgent_turret_r || dist_zone <= urgent_zone_r)
            && best_urgent.is_none_or(|(_, best_d)| dist_turret < best_d)
        {
            best_urgent = Some((idx, dist_turret));
        }
    }
    if let Some((idx, _)) = best_urgent.or(best_any) {
        return Some(CombatTarget::DroneIndex(idx));
    }

    pick_nearest_hitscan_building(owner_id, turret_x, turret_y, range, bases, balance)
}

/// Выбирает цель для дрона-Стрелка (`hitscan`) строго по режиму `mode`.
pub(crate) fn pick_shooter_target(
    drone: &Drone,
    mode: DroneCombatMode,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let range = balance.drones.spec(DroneKind::Shooter).range;

    match mode {
        DroneCombatMode::Entity(focus) => {
            resolve_focused_hit(drone.owner_id, focus, drone.x, drone.y, range, bases, balance)
                .map(CombatTarget::Building)
        }
        DroneCombatMode::Garrison => {
            find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, range, drones)
                .map(CombatTarget::DroneIndex)
        }
        DroneCombatMode::PointReady => {
            if let Some(idx) =
                find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, range, drones)
            {
                return Some(CombatTarget::DroneIndex(idx));
            }
            pick_nearest_hitscan_building(drone.owner_id, drone.x, drone.y, range, bases, balance)
        }
        DroneCombatMode::PointTransit | DroneCombatMode::Attractor(_) => None,
    }
}

fn pick_nearest_hitscan_building(
    owner_id: u32,
    from_x: f32,
    from_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let target = find_nearest_enemy_building(owner_id, from_x, from_y, range, bases, balance)?;
    resolve_focused_hit(owner_id, target, from_x, from_y, range, bases, balance)
        .map(CombatTarget::Building)
}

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
    let (bx, by) = arena::slot_world_pos(target_base.x, target_base.y, hit_slot, balance.world.hex_size);
    if (bx - from_x).hypot(by - from_y) <= range {
        Some(TargetSlot {
            owner_id: focus.owner_id,
            slot: hit_slot,
        })
    } else {
        None
    }
}

/// Находит индекс ближайшего живого вражеского дрона в радиусе `max_range`.
pub(crate) fn find_nearest_enemy_drone(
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
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> Option<TargetSlot> {
    let hex_size = balance.world.hex_size;
    let mut best: Option<(TargetSlot, f32)> = None;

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
            let (bx, by) = arena::slot_world_pos(other_base.x, other_base.y, slot, hex_size);
            let dist = (bx - x).hypot(by - y);
            if dist > max_range {
                continue;
            }
            if best.is_none_or(|(_, best_dist)| dist < best_dist) {
                best = Some((
                    TargetSlot {
                        owner_id: other_id,
                        slot,
                    },
                    dist,
                ));
            }
        }
    }

    best.map(|(target, _)| target)
}
