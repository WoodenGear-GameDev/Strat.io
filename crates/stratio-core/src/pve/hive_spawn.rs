//! Спавн и стартовая застройка системных баз Улья в Кольце 1 (`docs/architecture.md` §9).
//! Вынесено из `ai/hive.rs`, чтобы `ai/` оставался на 100% read-only к `WorldState`.

use std::f32::consts::TAU;

use crate::building::{self, BaseGrid};
use crate::config::BalanceConfig;
use crate::economy::EconomyState;
use crate::grid::{self, ALL_RHOMBUSES, AxialCoord};
use crate::types::{BuildingKind, DroneKind, ParticipantKind, SlotId};
use crate::world::{self, BaseShield, WorldState};

const HIVE_SPAWN_SALT: u64 = 0x38D1_3D2C_5F9A_7B1E;

/// Спавнит системную базу Улья в Кольце 1 без спавн-щита и собирает её стартовый аванпост.
pub(crate) fn spawn_hive(world: &mut WorldState, slot_index: u8, balance: &BalanceConfig) {
    let event_key = ((world.tick as u64) << 32) | (world.next_player_id() as u64);
    let mut seed = world::mix_seed(
        world.world_seed() ^ HIVE_SPAWN_SALT ^ event_key ^ ((slot_index as u64) << 24),
    );
    let (hx, hy) = pick_hive_spawn_pos(world, slot_index, balance, &mut seed);

    let nickname = format!("Улей #{}", slot_index + 1);
    let Some(hive_id) = world.spawn_base(nickname, ParticipantKind::Hive, balance) else {
        return;
    };
    let Some(base) = world.bases.get_mut(&hive_id) else {
        return;
    };

    base.x = hx;
    base.y = hy;
    base.combat.shield = BaseShield::None;

    let mut temp_economy = EconomyState::from_values(1_000_000.0, 1_000_000.0);
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    while base.grid.hq_level() < balance.pve.hive.hq_level {
        if building::upgrade(&mut base.grid, &mut temp_economy, hq_slot, balance).is_err() {
            break;
        }
    }
    seed_hive_outpost(&mut base.grid, &mut temp_economy, balance, &mut seed);

    base.economy = EconomyState::from_values(balance.pve.hive.energy_cap * 0.5, 0.0);
}

fn pick_hive_spawn_pos(
    world: &WorldState,
    slot_index: u8,
    balance: &BalanceConfig,
    seed: &mut u64,
) -> (f32, f32) {
    let mut hive_angles: Vec<f32> = world
        .bases
        .values()
        .filter(|b| b.is_hive())
        .map(|b| b.y.atan2(b.x).rem_euclid(TAU))
        .collect();
    hive_angles.sort_by(|a, b| a.total_cmp(b));

    let mid_angle = if hive_angles.is_empty() {
        let count = balance.pve.hive.count.max(1) as f32;
        (slot_index as f32) * (TAU / count) + world::next_unit_f32(seed) * 0.5
    } else if hive_angles.len() == 1 {
        (hive_angles[0] + TAU * 0.5).rem_euclid(TAU)
    } else {
        let mut best_gap = -1.0_f32;
        let mut best_mid = 0.0_f32;
        for i in 0..hive_angles.len() {
            let a = hive_angles[i];
            let b = if i + 1 < hive_angles.len() {
                hive_angles[i + 1]
            } else {
                hive_angles[0] + TAU
            };
            let gap = b - a;
            if gap > best_gap {
                best_gap = gap;
                best_mid = (a + gap * 0.5).rem_euclid(TAU);
            }
        }
        best_mid
    };

    let mut obstacles: Vec<(f32, f32)> = world.bases.values().map(|b| (b.x, b.y)).collect();
    obstacles.extend(world.attractors.items.iter().map(|a| (a.x, a.y)));

    let min_r = balance.world.spawn_min_radius;
    let max_r = balance.world.spawn_max_radius.max(min_r + 1.0);
    let mut best_pos = (min_r * mid_angle.cos(), min_r * mid_angle.sin());
    let mut best_min_dist = -1.0_f32;

    for _ in 0..8 {
        let angle = mid_angle + (world::next_unit_f32(seed) - 0.5) * 0.44;
        let radius = min_r + world::next_unit_f32(seed) * (max_r - min_r);
        let x = radius * angle.cos();
        let y = radius * angle.sin();
        let min_dist = obstacles
            .iter()
            .map(|&(ox, oy)| (x - ox).hypot(y - oy))
            .fold(f32::INFINITY, f32::min);
        if min_dist > best_min_dist {
            best_min_dist = min_dist;
            best_pos = (x, y);
        }
    }
    best_pos
}

fn seed_hive_outpost(
    grid: &mut BaseGrid,
    temp_economy: &mut EconomyState,
    balance: &BalanceConfig,
    seed: &mut u64,
) {
    let hive = &balance.pve.hive;

    for i in 0..hive.target_barracks {
        let Some(slot) = pick_random_full_slot(grid, BuildingKind::Barracks, seed) else {
            break;
        };
        if building::build(grid, temp_economy, slot, BuildingKind::Barracks, balance).is_ok() {
            let _ = building::upgrade(grid, temp_economy, slot, balance);
            let drone_kind = if i == 1 {
                DroneKind::Shooter
            } else {
                DroneKind::Raider
            };
            let _ = building::set_barracks_mode(grid, slot, false, drone_kind, balance);
        }
    }

    for _ in 0..hive.target_generators {
        let Some(slot) = pick_random_generator_slot(grid, seed) else {
            break;
        };
        if building::build(grid, temp_economy, slot, BuildingKind::Generator, balance).is_ok() {
            let _ = building::upgrade(grid, temp_economy, slot, balance);
        }
    }

    for _ in 0..hive.target_turrets {
        let Some(slot) = pick_spaced_outer_slot(grid, BuildingKind::Turret, balance.world.hex_size)
        else {
            break;
        };
        let _ = building::build(grid, temp_economy, slot, BuildingKind::Turret, balance);
    }
}

/// Выбирает внешний свободный целый гекс для модуля `kind` с максимальным разносом от уже стоящих того же типа.
pub(crate) fn pick_spaced_outer_slot(
    grid: &BaseGrid,
    kind: BuildingKind,
    hex_size: f32,
) -> Option<SlotId> {
    let existing: Vec<(f32, f32)> = grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == kind)
        .map(|(&slot, _)| grid::axial_to_pixel(slot.coord(), hex_size))
        .collect();

    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::NEG_INFINITY;
    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, kind) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let min_other = if existing.is_empty() {
            0.0
        } else {
            existing
                .iter()
                .map(|&(tx, ty)| (x - tx).hypot(y - ty))
                .fold(f32::INFINITY, f32::min)
        };
        let score = x.hypot(y) + min_other;
        if score > best_score {
            best_score = score;
            best_slot = Some(slot);
        }
    }
    best_slot
}

pub(crate) fn pick_random_full_slot(
    grid: &BaseGrid,
    kind: BuildingKind,
    seed: &mut u64,
) -> Option<SlotId> {
    let mut slots: Vec<SlotId> = grid
        .open_hexes()
        .iter()
        .map(|&c| SlotId::Full(c))
        .filter(|&slot| building::can_place(grid, slot, kind))
        .collect();
    if slots.is_empty() {
        return None;
    }
    slots.sort_by_key(|s| (s.coord().q, s.coord().r));
    Some(slots[(world::next_u64(seed) as usize) % slots.len()])
}

pub(crate) fn pick_random_generator_slot(grid: &BaseGrid, seed: &mut u64) -> Option<SlotId> {
    let mut slots: Vec<SlotId> = Vec::new();
    for &coord in grid.open_hexes() {
        for rh in ALL_RHOMBUSES {
            let slot = SlotId::Rhombus(coord, rh);
            if building::can_place(grid, slot, BuildingKind::Generator) {
                slots.push(slot);
            }
        }
    }
    if slots.is_empty() {
        return None;
    }
    slots.sort_by_key(|s| match *s {
        SlotId::Rhombus(c, r) => (c.q, c.r, r as u8),
        SlotId::Full(c) => (c.q, c.r, 255),
    });
    Some(slots[(world::next_u64(seed) as usize) % slots.len()])
}
