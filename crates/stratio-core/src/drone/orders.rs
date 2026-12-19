//! Управление приказами отряда, ретаргет при гибели/продаже слотов и расчёт `supply_cap`.

use std::collections::BTreeMap;

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::types::{BuildingKind, SlotId};
use crate::world::{Attractor, Crystal, DroneState, DronesState, PlayerBase, SquadOrder, SquadTarget};

use super::steering;

/// Суммарный лимит снабжения `supply_cap` по всем живым Казармам базы (для HUD и ИИ).
pub fn total_supply_cap(grid: &BaseGrid, balance: &BalanceConfig) -> usize {
    grid.buildings()
        .values()
        .filter(|b| b.kind == BuildingKind::Barracks)
        .map(|b| balance.buildings.level(BuildingKind::Barracks, b.level).supply_cap as usize)
        .sum()
}

/// Задаёт точку цели отряда игрока и переводит всех его дронов в `DroneState::Squad`.
pub(crate) fn order_squad_point(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    player_id: u32,
    x: f32,
    y: f32,
    balance: &BalanceConfig,
) {
    let Some(base) = bases.get(&player_id) else {
        return;
    };
    let r_dock = steering::dock_radius(base.grid.welzl().radius, balance);
    if (x - base.x).hypot(y - base.y) <= r_dock {
        recall_squad_home(drones, bases, player_id);
        return;
    }
    assign_squad_target(drones, bases, player_id, SquadTarget::Point { x, y });
}

/// Задаёт целью отряда конкретный вражеский модуль `(target_player_id, slot)`.
pub(crate) fn order_squad_entity(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    player_id: u32,
    target_player_id: u32,
    slot: SlotId,
    balance: &BalanceConfig,
) -> bool {
    if player_id == target_player_id || !bases.contains_key(&player_id) {
        return false;
    }
    let Some(tb) = bases.get(&target_player_id) else {
        return false;
    };
    if !tb.grid.has_building(slot) {
        return false;
    }
    let (tx, ty) = arena::slot_world_pos(tb.x, tb.y, slot, balance.world.hex_size);
    assign_squad_target(
        drones,
        bases,
        player_id,
        SquadTarget::Entity {
            target_player_id,
            slot,
            last_x: tx,
            last_y: ty,
        },
    );
    true
}

/// Задаёт целью отряда конкретный PvE-Аттрактор `attractor_id`.
pub(crate) fn order_squad_attractor(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    player_id: u32,
    attractor_id: u32,
) -> bool {
    if !bases.contains_key(&player_id) {
        return false;
    }
    let Some(attr) = attractors.iter().find(|a| a.id == attractor_id && a.hp > 0.0) else {
        return false;
    };
    assign_squad_target(
        drones,
        bases,
        player_id,
        SquadTarget::Attractor {
            attractor_id,
            last_x: attr.x,
            last_y: attr.y,
        },
    );
    true
}

/// Задаёт целью отряда конкретный энергетический кристалл `crystal_id`.
pub(crate) fn order_squad_crystal(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    crystals: &[Crystal],
    player_id: u32,
    crystal_id: u32,
) -> bool {
    if !bases.contains_key(&player_id) {
        return false;
    }
    let Some(crystal) = crystals.iter().find(|c| c.id == crystal_id && c.hp > 0.0) else {
        return false;
    };
    assign_squad_target(
        drones,
        bases,
        player_id,
        SquadTarget::Crystal {
            crystal_id,
            last_x: crystal.x,
            last_y: crystal.y,
        },
    );
    true
}

/// Отзывает всех дронов игрока обратно в гарнизон и сбрасывает приказ отряда.
pub(crate) fn recall_squad_home(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    player_id: u32,
) {
    if let Some(base) = bases.get_mut(&player_id) {
        base.squad.order = SquadOrder::None;
    }
    for d in &mut drones.items {
        if d.owner_id == player_id {
            d.state = DroneState::Garrison;
        }
    }
}

/// Переводит `SquadTarget::Entity` всех атакующих после исчезновения слота (`Some(slot)`)
/// или всей базы (`None`) на `next_slot` либо точку `fallback_xy`.
pub(crate) fn retarget_squads(
    bases: &mut BTreeMap<u32, PlayerBase>,
    victim_id: u32,
    slot_filter: Option<SlotId>,
    next_slot: Option<SlotId>,
    fallback_xy: Option<(f32, f32)>,
) {
    let matches_slot = |slot: SlotId| slot_filter.is_none_or(|target| target == slot);

    for base in bases.values_mut() {
        if let SquadOrder::Active {
            target:
                SquadTarget::Entity {
                    target_player_id,
                    slot,
                    last_x,
                    last_y,
                },
            had_drones,
        } = base.squad.order
            && target_player_id == victim_id
            && matches_slot(slot)
        {
            let (fx, fy) = fallback_xy.unwrap_or((last_x, last_y));
            let new_target = match next_slot {
                Some(ns) => SquadTarget::Entity {
                    target_player_id: victim_id,
                    slot: ns,
                    last_x: fx,
                    last_y: fy,
                },
                None => SquadTarget::Point { x: fx, y: fy },
            };
            base.squad.order = SquadOrder::Active {
                target: new_target,
                had_drones,
            };
        }
    }
}

/// Автосброс пустого отряда в конце тика (если все дроны отряда погибли и `auto_reinforce == false`).
pub(crate) fn clear_empty_squad_orders(
    drones: &DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
) {
    for base in bases.values_mut() {
        let SquadOrder::Active { had_drones, .. } = &mut base.squad.order else {
            continue;
        };
        let has_squad = drones
            .items
            .iter()
            .any(|d| d.owner_id == base.id && d.state.is_squad());
        if has_squad {
            *had_drones = true;
        } else if !base.squad.auto_reinforce && *had_drones {
            base.squad.order = SquadOrder::None;
        }
    }
}

fn assign_squad_target(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    player_id: u32,
    target: SquadTarget,
) {
    let mut had_drones = false;
    for d in &mut drones.items {
        if d.owner_id == player_id {
            d.state = DroneState::Squad;
            had_drones = true;
        }
    }
    if let Some(base) = bases.get_mut(&player_id) {
        base.squad.order = SquadOrder::Active { target, had_drones };
    }
}
