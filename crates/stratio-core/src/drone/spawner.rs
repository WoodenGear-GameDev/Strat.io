//! Спавн дронов из активных Казарм с проверкой локального `supply` и Энергии.
//! Опирается на docs/architecture.md §6 и §8: у каждой Казармы свой локальный лимит `3 / 4 / 6`,
//! независимая пауза и выбранный тип дрона (`Рейдер` Lv1+, `Стрелок` Lv2+, `Титан` Lv3).

use crate::building::{BaseGrid, BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::economy::EconomyState;
use crate::grid;

use super::model::{Drone, DroneRole, SquadTarget};

/// Золотой угол в радианах — равномерно распределяет стартовые углы орбиты новых дронов.
const GOLDEN_ANGLE_RAD: f32 = 2.3999632;

/// Продвигает таймеры спавна всех Казарм одной базы на шаг `dt_sec` и добавляет новых дронов в `drones`.
#[allow(clippy::too_many_arguments)]
pub fn step_barracks_spawns(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    auto_reinforce: bool,
    squad_target: SquadTarget,
    drones: &mut Vec<Drone>,
    next_drone_id: &mut u32,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 {
        return;
    }

    // Собираем список слотов Казарм, чтобы не держать одновременно изменяемую ссылку на `grid`
    // и вызывать вспомогательные расчёты.
    let barracks_slots: Vec<SlotId> = grid
        .buildings()
        .iter()
        .filter_map(|(&slot, building)| {
            if building.kind == BuildingKind::Barracks {
                Some(slot)
            } else {
                None
            }
        })
        .collect();

    for slot in barracks_slots {
        let Some(building) = grid.building_mut(slot) else {
            continue;
        };
        if building.barracks_paused {
            continue;
        }

        let drone_kind = building.barracks_drone;
        let drone_spec = balance.drones.spec(drone_kind);
        let level_spec = balance.buildings.level(BuildingKind::Barracks, building.level);

        // Проверяем локальный `supply` именно этой Казармы.
        let used_supply = barracks_used_supply(owner_id, slot, drones, balance);
        if used_supply + drone_spec.supply_cost > level_spec.supply_cap {
            building.spawn_timer_sec = 0.0;
            continue;
        }

        let spawn_interval = level_spec.spawn_interval_sec * drone_spec.spawn_interval_mult;
        building.spawn_timer_sec += dt_sec;
        if building.spawn_timer_sec < spawn_interval {
            continue;
        }
        if economy.energy < drone_spec.cost {
            // Таймер дошёл до готовности — ждём, пока накопится Энергия, не сбрасывая прогресс.
            building.spawn_timer_sec = spawn_interval;
            continue;
        }

        economy.energy -= drone_spec.cost;
        building.spawn_timer_sec = 0.0;

        let id = *next_drone_id;
        *next_drone_id = next_drone_id.wrapping_add(1);

        let (local_x, local_y) = grid::axial_to_pixel(slot.coord(), balance.world.hex_size);
        let send_to_squad = auto_reinforce && !matches!(squad_target, SquadTarget::None);
        let (role, en_route_manual) = if send_to_squad {
            (DroneRole::Squad, true)
        } else {
            (DroneRole::Garrison, false)
        };

        drones.push(Drone {
            id,
            owner_id,
            barracks_slot: slot,
            kind: drone_kind,
            role,
            x: base_x + local_x,
            y: base_y + local_y,
            recoil_vx: 0.0,
            recoil_vy: 0.0,
            hp: drone_spec.hp,
            max_hp: drone_spec.hp,
            attack_cooldown_sec: 0.0,
            en_route_manual,
            orbit_angle: (id as f32) * GOLDEN_ANGLE_RAD,
        });
    }
}

/// Считает суммарный `supply`, занятый живыми дронами, выпущенными конкретной Казармой `slot`.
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
