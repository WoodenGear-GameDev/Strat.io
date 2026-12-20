//! Выталкивание пересекающихся баз по дискам Ядра (`40`) и Узлов (`50`, `docs/architecture.md` §8).

use std::collections::BTreeMap;

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use crate::types::BuildingKind;
use crate::world::{Crystal, PlayerBase};

/// Небольшой зазор сверх радиуса диска базы при выталкивании кристаллов наружу (px).
const CRYSTAL_BASE_PAD_PX: f32 = 4.0;
/// Максимальная скорость плавного выталкивания кристалла из-под диска базы (px/с; быстрее `max_base_speed`).
const CRYSTAL_PUSH_SPEED_PX_PER_SEC: f32 = 240.0;

/// Один физический диск базы (Ядро или живой Узел) для мягкого скольжения и проверок клиренса.
#[derive(Clone, Copy)]
pub struct BaseDisk {
    pub owner_id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub is_node: bool,
}

/// Собирает физические диски одной базы: диск Ядра (`zone_radius`) и диски всех живых Узлов.
pub fn collect_base_disks(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    grid_data: &BaseGrid,
    balance: &BalanceConfig,
) -> Vec<BaseDisk> {
    let mut disks = vec![BaseDisk {
        owner_id,
        x: base_x,
        y: base_y,
        radius: arena::zone_radius(grid_data.hq_level(), balance),
        is_node: false,
    }];

    let node_r = arena::node_disk_radius(balance);
    for (&slot, b) in grid_data.buildings() {
        if b.kind == BuildingKind::Node {
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), balance.world.hex_size);
            disks.push(BaseDisk {
                owner_id,
                x: base_x + cx,
                y: base_y + cy,
                radius: node_r,
                is_node: true,
            });
        }
    }
    disks
}

/// Плавно выталкивает кристаллы, попавшие под диски баз (Ядра или Узлов), на внешнюю границу диска.
/// База при этом не тормозится: при езде на Движках кристалл плавно скользит вдоль края базы,
/// а после Гиперпрыжка мягко разъезжается из-под приземлившейся базы без резких рывков.
pub(crate) fn push_crystals_out_of_bases(
    bases: &BTreeMap<u32, PlayerBase>,
    crystals: &mut [Crystal],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || bases.is_empty() || crystals.is_empty() {
        return;
    }

    let mut all_disks: Vec<BaseDisk> = Vec::with_capacity(bases.len() * 2);
    for (&id, base) in bases.iter() {
        all_disks.extend(collect_base_disks(id, base.x, base.y, &base.grid, balance));
    }

    let max_step = CRYSTAL_PUSH_SPEED_PX_PER_SEC * dt_sec;
    let map_radius = balance.world.map_radius;
    for crystal in crystals.iter_mut() {
        let (mut push_x, mut push_y) = (0.0_f32, 0.0_f32);
        for disk in &all_disks {
            let min_dist = disk.radius + crystal.radius + CRYSTAL_BASE_PAD_PX;
            let dx = crystal.x - disk.x;
            let dy = crystal.y - disk.y;
            let dist = dx.hypot(dy);
            if dist >= min_dist {
                continue;
            }
            let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
            let overlap = min_dist - dist;
            push_x += nx * overlap;
            push_y += ny * overlap;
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

/// Минимальный зазор между двумя дисками баз (`50` если хотя бы один Узел, иначе `40`).
pub(super) fn disk_clearance(a_is_node: bool, b_is_node: bool, balance: &BalanceConfig) -> f32 {
    if a_is_node || b_is_node {
        balance.world.teleport_node_clearance
    } else {
        balance.world.teleport_zone_clearance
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
            let min_dist = a.radius + b.radius + disk_clearance(a.is_node, b.is_node, balance);
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let dist = dx.hypot(dy);
            if dist >= min_dist {
                continue;
            }

            let push = ((min_dist - dist) * 0.5).min(strength);
            let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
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
