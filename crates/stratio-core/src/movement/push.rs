//! Выталкивание пересекающихся баз по дискам Ядра и Узлов без зазоров (`docs/architecture.md` §8).

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use stratio_types::{AxialCoord, BuildingKind};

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
