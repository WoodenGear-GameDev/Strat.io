//! Выталкивание пересекающихся баз по дискам Ядра и Узлов без зазоров (`docs/architecture.md` §8).

use std::collections::BTreeMap;

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use stratio_types::{AxialCoord, BuildingKind};
use crate::world::Crystal;

/// Небольшой зазор сверх радиуса диска базы при выталкивании кристаллов наружу (px).
const CRYSTAL_BASE_PAD_PX: f32 = 4.0;
/// Максимальная скорость плавного выталкивания кристалла из-под диска базы (px/с; быстрее `max_base_speed`).
const CRYSTAL_PUSH_SPEED_PX_PER_SEC: f32 = 240.0;

/// Один физический диск базы (Ядро или живой Узел) для мягкого скольжения и проверок касания.
#[derive(Clone, Copy)]
pub struct BaseDisk {
    pub owner_id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Собирает физические диски базы по уровню Ядра и координатам всех живых Узлов.
/// Переиспользуется и ядром (`collect_base_disks`), и WASM-клиентом для чужих `BaseSnapshot`.
pub fn collect_disks_from_nodes(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    hq_level: u8,
    node_coords: &[AxialCoord],
    balance: &BalanceConfig,
) -> Vec<BaseDisk> {
    let mut disks = Vec::with_capacity(1 + node_coords.len());
    disks.push(BaseDisk {
        owner_id,
        x: base_x,
        y: base_y,
        radius: arena::zone_radius(hq_level, balance),
    });

    let node_r = arena::node_disk_radius(balance);
    for &coord in node_coords {
        let (cx, cy) = grid::axial_to_pixel(coord, balance.world.hex_size);
        disks.push(BaseDisk {
            owner_id,
            x: base_x + cx,
            y: base_y + cy,
            radius: node_r,
        });
    }
    disks
}

/// Собирает физические диски одной базы: диск Ядра (`zone_radius`) и диски всех живых Узлов.
pub fn collect_base_disks(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    grid_data: &BaseGrid,
    balance: &BalanceConfig,
) -> Vec<BaseDisk> {
    let node_coords: Vec<AxialCoord> = grid_data
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| (b.kind == BuildingKind::Node).then_some(slot.coord()))
        .collect();
    collect_disks_from_nodes(owner_id, base_x, base_y, grid_data.hq_level(), &node_coords, balance)
}

/// Плавно выталкивает кристаллы, попавшие под диски баз (Ядра или Узлов), на внешнюю границу диска.
pub(super) fn push_crystals_out_of_bases(
    all_disks: &[BaseDisk],
    crystals: &mut [Crystal],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || all_disks.is_empty() || crystals.is_empty() {
        return;
    }

    let max_step = CRYSTAL_PUSH_SPEED_PX_PER_SEC * dt_sec;
    let map_radius = balance.world.map_radius;
    for crystal in crystals.iter_mut() {
        let (mut push_x, mut push_y) = (0.0_f32, 0.0_f32);
        for disk in all_disks {
            let min_dist = disk.radius + crystal.radius + CRYSTAL_BASE_PAD_PX;
            if let Some((nx, ny, overlap)) =
                arena::circle_overlap(crystal.x, crystal.y, disk.x, disk.y, min_dist)
            {
                push_x += nx * overlap;
                push_y += ny * overlap;
            }
        }
        let push_len = push_x.hypot(push_y);
        if push_len > 1e-4 {
            let step = push_len.min(max_step);
            crystal.x += (push_x / push_len) * step;
            crystal.y += (push_y / push_len) * step;
            let max_r = (map_radius - crystal.radius).max(1.0);
            (crystal.x, crystal.y) = arena::clamp_to_radius(crystal.x, crystal.y, max_r);
        }
    }
}

/// Рассчитывает мягкие сдвиги `(owner_id, dx, dy)` для всех пересекающихся пар дисков разных баз.
pub(super) fn compute_base_push_deltas(
    all_disks: &[BaseDisk],
    dt_sec: f32,
    balance: &BalanceConfig,
) -> Vec<(u32, f32, f32)> {
    let mut deltas: BTreeMap<u32, (f32, f32)> = BTreeMap::new();
    let strength = balance.world.zone_repulsion_strength * dt_sec;

    for i in 0..all_disks.len() {
        let a = all_disks[i];
        for b in all_disks.iter().skip(i + 1) {
            if a.owner_id == b.owner_id {
                continue;
            }
            let min_dist = a.radius + b.radius;
            let Some((nx, ny, overlap)) = arena::circle_overlap(b.x, b.y, a.x, a.y, min_dist) else {
                continue;
            };

            let push = (overlap * 0.5).min(strength);
            let entry_a = deltas.entry(a.owner_id).or_default();
            entry_a.0 -= nx * push;
            entry_a.1 -= ny * push;
            let entry_b = deltas.entry(b.owner_id).or_default();
            entry_b.0 += nx * push;
            entry_b.1 += ny * push;
        }
    }
    deltas.into_iter().map(|(id, (dx, dy))| (id, dx, dy)).collect()
}
