//! Выталкивание пересекающихся баз по дискам Ядра (`40`) и Узлов (`50`, `docs/architecture.md` §8).

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use crate::types::BuildingKind;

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

/// Рассчитывает мягкие сдвиги `(owner_id, dx, dy)` для всех пересекающихся пар дисков разных баз.
pub(super) fn compute_base_push_deltas(
    all_disks: &[BaseDisk],
    dt_sec: f32,
    balance: &BalanceConfig,
) -> Vec<(u32, f32, f32)> {
    let mut deltas: Vec<(u32, f32, f32)> = Vec::new();
    let strength = balance.world.zone_repulsion_strength * dt_sec;

    for i in 0..all_disks.len() {
        let a = all_disks[i];
        for b in all_disks.iter().skip(i + 1) {
            if a.owner_id == b.owner_id {
                continue;
            }
            let clearance = if a.is_node || b.is_node {
                balance.world.teleport_node_clearance
            } else {
                balance.world.teleport_zone_clearance
            };
            let min_dist = a.radius + b.radius + clearance;
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let dist = dx.hypot(dy);
            if dist >= min_dist {
                continue;
            }

            let overlap = min_dist - dist;
            let push = (overlap * 0.5).min(strength);
            let (nx, ny) = if dist > 1e-3 {
                (dx / dist, dy / dist)
            } else {
                (1.0, 0.0)
            };

            add_delta(&mut deltas, a.owner_id, -nx * push, -ny * push);
            add_delta(&mut deltas, b.owner_id, nx * push, ny * push);
        }
    }
    deltas
}

fn add_delta(deltas: &mut Vec<(u32, f32, f32)>, owner_id: u32, dx: f32, dy: f32) {
    for entry in deltas.iter_mut() {
        if entry.0 == owner_id {
            entry.1 += dx;
            entry.2 += dy;
            return;
        }
    }
    deltas.push((owner_id, dx, dy));
}
