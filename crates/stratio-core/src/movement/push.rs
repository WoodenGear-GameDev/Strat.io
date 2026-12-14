//! Выталкивание пересекающихся баз по дискам Ядра/Узлов и отражение вражеских дронов от щитов.
//! Опирается на docs/architecture.md §7 и §8.

use crate::building::{BaseGrid, BuildingKind};
use crate::config::BalanceConfig;
use crate::drone::Drone;
use crate::grid;

use super::rings;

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
        radius: rings::zone_radius(grid_data.hq_level(), balance),
        is_node: false,
    }];

    let node_r = (balance.buildings.node_hex_radius as f32 + 0.5) * balance.world.hex_size;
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
/// Клиренс: `40` px между дисками Ядер и `50` px, если участвует диск Узла.
pub fn compute_base_push_deltas(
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

/// Физически выталкивает вражеских дронов из активных щитов баз (`zone_radius + 18` вокруг Ядра).
///
/// При контакте со щитом дрон выносится на границу щита и получает импульс отдачи `165.0`
/// (плюс отражение `1.4x`), чтобы невозможно было пролезть под щит.
pub fn push_drones_out_of_shields(
    drones: &mut [Drone],
    shielded_bases: &[(u32, f32, f32, f32)],
    balance: &BalanceConfig,
) {
    let extra = balance.world.shield_push_extra_radius;
    let impulse = balance.world.shield_push_impulse;
    let reflect = balance.world.shield_reflect_mult;

    for &(base_owner, bx, by, zr) in shielded_bases {
        let shield_r = zr + extra;
        for d in drones.iter_mut() {
            if d.owner_id == base_owner {
                continue;
            }
            let dr = balance.drones.spec(d.kind).radius;
            let min_dist = shield_r + dr;
            let dx = d.x - bx;
            let dy = d.y - by;
            let dist = dx.hypot(dy);
            if dist >= min_dist {
                continue;
            }

            let (nx, ny) = if dist > 1e-3 {
                (dx / dist, dy / dist)
            } else {
                (1.0, 0.0)
            };
            d.x = bx + nx * (min_dist + 1.0);
            d.y = by + ny * (min_dist + 1.0);

            let inward = -(d.recoil_vx * nx + d.recoil_vy * ny).max(0.0);
            let push_v = impulse + inward * reflect;
            d.recoil_vx = nx * push_v;
            d.recoil_vy = ny * push_v;
        }
    }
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
