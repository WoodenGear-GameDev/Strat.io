//! Спавн дронов из активных Казарм с проверкой локального `supply` и Энергии (`docs/architecture.md` §6, §8).

use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use stratio_types::{BuildingKind, SlotId};
use crate::world::{Drone, DroneState, DronesState, PlayerBase};

/// Золотой угол в радианах — равномерно распределяет стартовые углы орбиты новых дронов.
const GOLDEN_ANGLE_RAD: f32 = 2.3999632;

/// Суммарный лимит снабжения `supply_cap` по всем живым Казармам базы (для HUD и ИИ).
pub fn total_supply_cap(grid: &BaseGrid, balance: &BalanceConfig) -> usize {
    grid.buildings()
        .values()
        .filter(|b| b.kind == BuildingKind::Barracks)
        .map(|b| balance.buildings.level(BuildingKind::Barracks, b.level).supply_cap as usize)
        .sum()
}

/// Продвигает таймеры спавна всех Казарм одной базы `base` на шаг `dt_sec`.
pub(crate) fn step_barracks_for_base(
    drones: &mut DronesState,
    base: &mut PlayerBase,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 {
        return;
    }

    let barracks_slots: Vec<SlotId> = base
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| (b.kind == BuildingKind::Barracks).then_some(slot))
        .collect();

    for slot in barracks_slots {
        let Some((level, drone_kind, spawn_timer_sec)) =
            base.grid.barracks_spawn_timer_mut(slot)
        else {
            continue;
        };

        let drone_spec = balance.drones.spec(drone_kind);
        let level_spec = balance.buildings.level(BuildingKind::Barracks, level);

        let spawn_interval = level_spec.spawn_interval_sec * drone_spec.spawn_interval_mult;
        if barracks_used_supply(base.id, slot, &drones.items, balance) + drone_spec.supply_cost
            > level_spec.supply_cap
        {
            *spawn_timer_sec = spawn_interval;
            continue;
        }

        *spawn_timer_sec = (*spawn_timer_sec - dt_sec).max(0.0);
        if *spawn_timer_sec > 0.0 {
            continue;
        }
        if !base.economy.spend_energy(drone_spec.cost) {
            continue;
        }

        *spawn_timer_sec = spawn_interval;
        let id = drones.next_id;
        drones.next_id = drones.next_id.wrapping_add(1);

        let (local_x, local_y) = grid::axial_to_pixel(slot.coord(), balance.world.hex_size);
        let state = if base.squad.auto_reinforce && base.squad.order.is_active() {
            DroneState::Squad
        } else {
            DroneState::Garrison
        };

        drones.items.push(Drone {
            id,
            owner_id: base.id,
            barracks_slot: slot,
            kind: drone_kind,
            state,
            point_ready: false,
            x: base.x + local_x,
            y: base.y + local_y,
            hp: drone_spec.hp,
            max_hp: drone_spec.hp,
            attack_cooldown_sec: 0.0,
            orbit_angle: (id as f32) * GOLDEN_ANGLE_RAD,
        });
    }
}

fn barracks_used_supply(
    owner_id: u32,
    slot: SlotId,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> u8 {
    let mut used: u8 = 0;
    for drone in drones {
        if drone.owner_id == owner_id && drone.barracks_slot == slot {
            used = used.saturating_add(balance.drones.spec(drone.kind).supply_cost);
        }
    }
    used
}
